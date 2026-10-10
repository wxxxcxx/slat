//! The one private, size-bounded log sink both launch paths write to.
//!
//! `docs/LOGGING.md` stage 3 asks for a single per-user sink instead of two
//! launchd-captured console streams: one place to look for a foreground run and
//! a launchd run alike, bounded so a wedged daemon cannot fill the disk, and
//! written off the main thread so a slow or full disk never stalls the `AppKit`
//! event loop that draws the Bar.
//!
//! The shape is deliberately small: a directory, a live file that rotates when
//! it would exceed [`MAX_FILE_BYTES`], [`RETAINED_FILES`] files in total, and a
//! channel between the tracing layer and the writer thread. Everything the
//! writer thread cannot do — a full channel, a disk error — is counted and
//! surfaced rather than blocking or panicking, because a log that stops the
//! window manager is worse than a log with holes in it.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

/// The most one file may hold before the writer rotates to the next.
pub(crate) const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// How many files are kept: the live one plus this many rotations. The oldest is
/// discarded when a rotation would exceed it, so the sink's total footprint is
/// [`MAX_FILE_BYTES`] times [`RETAINED_FILES`] and never more.
pub(crate) const RETAINED_FILES: usize = 5;

/// The file name of the live file. Rotations keep the stem and add a number.
const LIVE_FILE: &str = "spool.log";

/// The version of the record format the sink writes.
///
/// A reader that meets a version it does not know must refuse rather than guess:
/// a silently mis-parsed log is worse than no log. The console layer keeps the
/// compact human form; only the sink carries this.
pub(crate) const RECORD_SCHEMA: u32 = 1;

/// How many formatted lines may sit between the tracing layer and the writer
/// thread. The layer never blocks, so this is the bound on what a burst can
/// delay; past it the surplus is counted and dropped.
const QUEUE_DEPTH: usize = 1024;

/// One launch path's worth of log lines, handed to the writer thread.
///
/// Lines arrive already formatted by the tracing layer, so the writer thread
/// does no formatting and holds no tracing state.
enum WriteRequest {
    Line(Vec<u8>),
    Flush,
}

/// What the writer thread could not do, and how often.
///
/// Counted rather than raised: a full queue or a failing disk is a condition to
/// report once, not a reason to stop the daemon or to block the main thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SinkOverflow {
    /// Lines the queue could not take because it was full.
    pub dropped: u64,
    /// Writes the filesystem refused.
    pub write_errors: u64,
}

/// Shared counters the writer thread publishes and a reader can observe.
#[derive(Debug, Default)]
struct SinkCounters {
    dropped: AtomicU64,
    write_errors: AtomicU64,
}

/// The sink: where it writes, and the counters it publishes.
pub(crate) struct LogStore {
    directory: PathBuf,
    counters: Arc<SinkCounters>,
}

impl LogStore {
    /// Opens the sink in `directory`, which is created if absent.
    ///
    /// The directory and the live file are private to the user (0700 / 0600):
    /// log lines name processes and window ids, which is not information the
    /// rest of the machine should be able to read.
    ///
    /// # Errors
    ///
    /// Returns the underlying filesystem error if the directory or the live
    /// file cannot be created.
    pub fn open(directory: impl Into<PathBuf>) -> io::Result<Self> {
        let directory = directory.into();
        fs::create_dir_all(&directory)?;
        restrict_directory(&directory)?;
        let store = Self {
            directory,
            counters: Arc::new(SinkCounters::default()),
        };
        // Opening the live file up front surfaces an unwritable sink while the
        // daemon is still starting, rather than on the first log line.
        store.open_live_file()?;
        Ok(store)
    }

    /// The sink's directory.
    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    /// The live file lines are being appended to.
    pub(crate) fn live_file(&self) -> PathBuf {
        self.directory.join(LIVE_FILE)
    }

    /// Every file the sink may currently hold, oldest rotation first.
    ///
    /// A reader that wants the whole retained history reads these in order;
    /// missing rotations are simply absent.
    pub(crate) fn retained_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for index in (1..RETAINED_FILES).rev() {
            let path = self.directory.join(rotated_name(index));
            if path.exists() {
                files.push(path);
            }
        }
        let live = self.live_file();
        if live.exists() {
            files.push(live);
        }
        files
    }

    /// What the writer could not do so far.
    pub(crate) fn overflow(&self) -> SinkOverflow {
        SinkOverflow {
            dropped: self.counters.dropped.load(Ordering::Relaxed),
            write_errors: self.counters.write_errors.load(Ordering::Relaxed),
        }
    }

    /// Starts the writer thread and returns the handle a tracing layer writes
    /// through.
    ///
    /// The thread owns the file; the handle only queues bytes. Dropping the
    /// handle closes the queue, which is how the daemon asks for a final flush:
    /// the thread drains what is queued, flushes, and exits.
    pub(crate) fn spawn_writer(self: &Arc<Self>) -> io::Result<LogStoreWriter> {
        let (sender, receiver) = mpsc::sync_channel::<WriteRequest>(QUEUE_DEPTH);
        let store = Arc::clone(self);
        std::thread::Builder::new()
            .name("spool-log-writer".to_string())
            .spawn(move || store.write_loop(receiver))?;
        Ok(LogStoreWriter {
            sender,
            counters: Arc::clone(&self.counters),
        })
    }

    fn open_live_file(&self) -> io::Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.live_file())?;
        restrict_file(&file)?;
        Ok(file)
    }

    fn write_loop(&self, receiver: Receiver<WriteRequest>) {
        let mut file = match self.open_live_file() {
            Ok(file) => Some(file),
            Err(error) => {
                // Without a file there is nothing to write; record the failure
                // and keep draining so the queue never backs up on a dead sink.
                self.counters.write_errors.fetch_add(1, Ordering::Relaxed);
                tracing::error!(%error, "log sink has no writable file");
                None
            }
        };
        let mut size = file
            .as_ref()
            .map_or(0, |file| file.metadata().map_or(0, |m| m.len()));
        while let Ok(request) = receiver.recv() {
            match request {
                WriteRequest::Line(line) => {
                    if size + line.len() as u64 > MAX_FILE_BYTES {
                        match self.rotate(&mut file) {
                            Ok(()) => size = 0,
                            Err(error) => {
                                self.counters.write_errors.fetch_add(1, Ordering::Relaxed);
                                tracing::warn!(%error, "log rotation failed; continuing in this file");
                            }
                        }
                    }
                    if let Some(file) = file.as_mut()
                        && let Err(error) = file.write_all(&line)
                    {
                        self.counters.write_errors.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(%error, "log write failed");
                        continue;
                    }
                    size += line.len() as u64;
                }
                WriteRequest::Flush => {
                    if let Some(file) = file.as_mut()
                        && let Err(error) = file.flush()
                    {
                        self.counters.write_errors.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(%error, "log flush failed");
                    }
                }
            }
        }
        // The queue closed: this is the shutdown flush.
        if let Some(file) = file.as_mut() {
            _ = file.flush();
        }
    }

    /// Moves the live file to the next rotation and opens a fresh live file.
    fn rotate(&self, live: &mut Option<File>) -> io::Result<()> {
        if let Some(file) = live.as_mut() {
            file.flush()?;
        }
        *live = None;
        let oldest = self.directory.join(rotated_name(RETAINED_FILES - 1));
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }
        for index in (1..RETAINED_FILES - 1).rev() {
            let from = self.directory.join(rotated_name(index));
            let to = self.directory.join(rotated_name(index + 1));
            if from.exists() {
                fs::rename(&from, &to)?;
            }
        }
        let live_path = self.live_file();
        if live_path.exists() {
            fs::rename(&live_path, self.directory.join(rotated_name(1)))?;
        }
        *live = Some(self.open_live_file()?);
        Ok(())
    }
}

/// The name of rotation `index`: `spool.log` for the live file is not used here,
/// rotations are `spool.1.log` through `spool.4.log`.
fn rotated_name(index: usize) -> String {
    format!("spool.{index}.log")
}

/// The handle a tracing layer writes through.
///
/// It never blocks: a full queue is counted and the line is dropped, because the
/// alternative is stalling the `AppKit` event loop that draws the Bar.
pub(crate) struct LogStoreWriter {
    sender: SyncSender<WriteRequest>,
    counters: Arc<SinkCounters>,
}

impl LogStoreWriter {
    /// Queues one already-formatted line, newline included.
    pub(crate) fn write_line(&self, line: Vec<u8>) {
        match self.sender.try_send(WriteRequest::Line(line)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.counters.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {
                self.counters.write_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Asks the writer thread to flush what it has taken.
    pub(crate) fn flush(&self) {
        _ = self.sender.try_send(WriteRequest::Flush);
    }
}

/// Reports what the sink could not do, once, when the daemon lets it go.
///
/// The plan asks for dropped records and disk errors to be surfaced rather than
/// silently absorbed, and this is the last moment they can be: the console layer
/// is independent of the sink, so the report still reaches the terminal even
/// when the sink itself is what failed. Without it, a queue that filled would
/// leave no trace anywhere.
impl Drop for LogStore {
    fn drop(&mut self) {
        let overflow = self.overflow();
        if overflow.dropped > 0 || overflow.write_errors > 0 {
            tracing::warn!(
                dropped = overflow.dropped,
                write_errors = overflow.write_errors,
                "log sink ended with records it could not write"
            );
        }
    }
}

/// Makes the directory readable and writable by its owner alone.
fn restrict_directory(directory: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
}

/// Makes one file readable and writable by its owner alone.
fn restrict_file(file: &File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

/// The per-user state directory the sink lives in, following the same XDG
/// convention the config file does.
///
/// `XDG_STATE_HOME` when set, `$HOME/.local/state` otherwise, then
/// `spool/log`. Log lines name processes and window ids, so the directory is
/// created private.
pub(crate) fn state_directory() -> io::Result<PathBuf> {
    let state_home = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "neither XDG_STATE_HOME nor HOME is set",
            )
        })?;
    Ok(state_home.join("spool").join("log"))
}

/// A writer that hands the sink's `MakeWriter` implementation the bytes of each
/// event, one line at a time.
///
/// The record format the sink stores: `tracing`'s JSON with the schema version as
/// a first-class field.
///
/// `tracing`'s own JSON formatter has no hook for a static field, so a version
/// cannot ride along inside it — the alternative was splicing one onto the head
/// of each line, which is a transformation invisible to the reader and easy to
/// break. Formatting here instead keeps the schema where a reader looks for it,
/// and reuses `JsonVisitor` for the fields so their encoding is exactly the one
/// `tracing` produces.
pub(crate) struct SchemaJson {
    timer: tracing_subscriber::fmt::time::SystemTime,
}

impl SchemaJson {
    pub(crate) fn new() -> Self {
        Self {
            timer: tracing_subscriber::fmt::time::SystemTime,
        }
    }
}

impl<S, N> tracing_subscriber::fmt::FormatEvent<S, N> for SchemaJson
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> tracing_subscriber::fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> fmt::Result {
        use tracing_subscriber::field::VisitOutput as _;
        use tracing_subscriber::fmt::time::FormatTime as _;

        let meta = event.metadata();

        // The fields are written into their own buffer, because the object that
        // holds them has to be a value inside this record rather than a sibling
        // of its keys.
        let mut fields = String::new();
        let mut visitor =
            tracing_subscriber::fmt::format::JsonVisitor::new(&mut fields as &mut dyn fmt::Write);
        event.record(&mut visitor);
        visitor.finish()?;

        let mut timestamp = String::new();
        self.timer
            .format_time(&mut tracing_subscriber::fmt::format::Writer::new(
                &mut timestamp,
            ))?;

        // Hand-written rather than serialized: the record is small, its keys are
        // fixed, and writing it directly keeps the schema first in the object
        // where a reader greps for it.
        write!(
            writer,
            "{{\"schema\":{schema},\"timestamp\":\"{timestamp}\",\"level\":\"{level}\",\
             \"fields\":{fields},\"target\":\"{target}\"",
            schema = RECORD_SCHEMA,
            timestamp = timestamp.replace('\\', "\\\\").replace('"', "\\\""),
            level = meta.level().as_str(),
            fields = fields,
            target = meta.target(),
        )?;
        if let Some(file) = meta.file() {
            write!(
                writer,
                ",\"filename\":\"{}\",\"line_number\":{}",
                file.replace('\\', "\\\\").replace('"', "\\\""),
                meta.line().unwrap_or(0)
            )?;
        }
        writeln!(writer, "}}")
    }
}

/// A writer that takes the bytes of one event, then queues the line when the
/// formatter is done with it.
///
/// The formatter finishes an event by dropping its writer, which is the only
/// hook for "this line is finished" — so the buffer is owned, not shared, and
/// `Drop` commits it. A shared buffer would let two events' bytes interleave and
/// would leave nothing to commit.
pub(crate) struct LineBuffer {
    pending: Vec<u8>,
    sink: Arc<LogStoreWriter>,
}

impl LineBuffer {
    pub(crate) fn new(sink: Arc<LogStoreWriter>) -> Self {
        Self {
            pending: Vec::new(),
            sink,
        }
    }
    /// Ends the current line and queues it.
    ///
    /// The formatter writes the schema itself, so a line arrives complete and
    /// this adds nothing to it.
    fn commit(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if self.pending.last() != Some(&b'\n') {
            self.pending.push(b'\n');
        }
        let line = std::mem::take(&mut self.pending);
        self.sink.write_line(line);
    }
}

impl Write for LineBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.commit();
        self.sink.flush();
        Ok(())
    }
}

impl Drop for LineBuffer {
    fn drop(&mut self) {
        self.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory no other test is using, removed when the test ends.
    fn test_directory(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("spool-log-store-{name}-{}", std::process::id()));
        _ = fs::remove_dir_all(&directory);
        directory
    }

    /// Writes `lines` lines and waits until the sink has taken every one of them.
    ///
    /// The queue is bounded and `write_line` never blocks, so a producer that
    /// outruns the writer thread is *dropped and counted* — by design. A test
    /// that fills the queue faster than the writer drains it therefore observes a
    /// nondeterministic amount of data, which is useless for asserting rotation.
    /// Pacing in batches the queue can hold keeps every line, and waiting on the
    /// filesystem (the only place the writer publishes anything) makes the wait
    /// an observation rather than a guess.
    fn write_batch(store: &LogStore, writer: &LogStoreWriter, lines: usize, bytes_per_line: usize) {
        let mut line = vec![b'a'; bytes_per_line];
        for _ in 0..lines {
            line.truncate(bytes_per_line);
            line.push(b'\n');
            writer.write_line(line.clone());
        }
        let expected = (lines * (bytes_per_line + 1)) as u64;
        let _ = store;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let landed = fs::metadata(store.live_file()).map_or(0, |meta| meta.len());
            let rotations: u64 = store
                .retained_files()
                .iter()
                .filter(|path| !path.ends_with(LIVE_FILE))
                .map(|path| fs::metadata(path).map_or(0, |meta| meta.len()))
                .sum();
            if landed + rotations >= expected {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "only {landed} of {expected} bytes landed; the sink dropped lines"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn the_live_file_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;

        let directory = test_directory("private");
        let store = LogStore::open(&directory).expect("sink opens");
        let mode = fs::metadata(store.live_file())
            .expect("live file exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "log lines name processes and window ids");
        let directory_mode = fs::metadata(&directory)
            .expect("directory exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(directory_mode, 0o700);
        _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_line_past_the_cap_rotates_and_keeps_five_files() {
        let directory = test_directory("rotation");
        let store = Arc::new(LogStore::open(&directory).expect("sink opens"));
        let writer = store.spawn_writer().expect("writer starts");

        // Each batch is one mebibyte of line, and the cap is ten, so the batch
        // count is what decides how many rotations happen. The queue is counted
        // in messages, not bytes, so a handful of large lines is well within it
        // and nothing is dropped.
        let per_batch = 8;
        let bytes_per_line = 1024 * 1024;
        let batches = RETAINED_FILES * 2;
        for _ in 0..batches {
            write_batch(&store, &writer, per_batch, bytes_per_line);
        }
        drop(writer);
        std::thread::sleep(std::time::Duration::from_millis(200));

        let files = store.retained_files();
        assert_eq!(
            files.len(),
            RETAINED_FILES,
            "the live file plus {RETAINED_FILES} rotations, and no more"
        );
        for file in &files {
            let size = fs::metadata(file).expect("rotation exists").len();
            assert!(
                size <= MAX_FILE_BYTES,
                "{} holds {size}, past the cap",
                file.display()
            );
        }
        assert!(
            files.last().expect("a live file").ends_with(LIVE_FILE),
            "the newest file is the live one"
        );
        _ = fs::remove_dir_all(&directory);
    }

    /// The queue is the bound on what a burst can delay, and past it the surplus
    /// is counted rather than blocking the main thread.
    #[test]
    fn a_full_queue_counts_and_drops_rather_than_blocking() {
        let directory = test_directory("overflow");
        let store = Arc::new(LogStore::open(&directory).expect("sink opens"));
        let writer = store.spawn_writer().expect("writer starts");

        // The writer thread is draining, so this fills the queue only if the
        // lines are produced faster than it can write them: produce a great many.
        let line = vec![b'y'; 4096];
        for _ in 0..QUEUE_DEPTH * 64 {
            let mut line = line.clone();
            line.push(b'\n');
            writer.write_line(line);
        }

        // The store reads the same counters the handle publishes to.
        let overflow = store.overflow();
        assert!(
            overflow.dropped > 0,
            "a queue past its depth must count what it could not take"
        );
        assert_eq!(overflow.write_errors, 0, "dropping is not a write failure");
        drop(writer);
        _ = fs::remove_dir_all(&directory);
    }

    /// Closing the handle drains what is queued and flushes: a daemon that stops
    /// must not lose the lines it already accepted.
    #[test]
    fn closing_the_handle_flushes_what_it_accepted() {
        let directory = test_directory("shutdown");
        let store = Arc::new(LogStore::open(&directory).expect("sink opens"));
        let writer = store.spawn_writer().expect("writer starts");

        let mut line = b"shutdown flush".to_vec();
        line.push(b'\n');
        writer.write_line(line);
        // Dropping the handle closes the queue; the thread drains, flushes, exits.
        drop(writer);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let contents = loop {
            if let Ok(contents) = fs::read_to_string(store.live_file())
                && contents.contains("shutdown flush")
            {
                break contents;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the accepted line never reached the file"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(contents.ends_with('\n'), "each line is newline terminated");
        _ = fs::remove_dir_all(&directory);
    }

    /// A rotation discards the oldest file rather than growing the footprint:
    /// the sink's total is capped by construction, not by hope.
    #[test]
    fn rotation_discards_the_oldest_file() {
        let directory = test_directory("discard");
        let store = Arc::new(LogStore::open(&directory).expect("sink opens"));
        let writer = store.spawn_writer().expect("writer starts");

        let per_batch = 8;
        let bytes_per_line = 1024 * 1024;
        for _ in 0..RETAINED_FILES * 3 {
            write_batch(&store, &writer, per_batch, bytes_per_line);
        }
        drop(writer);
        std::thread::sleep(std::time::Duration::from_millis(200));

        let files = store.retained_files();
        assert_eq!(files.len(), RETAINED_FILES);
        let total: u64 = files
            .iter()
            .map(|file| fs::metadata(file).expect("rotation exists").len())
            .sum();
        assert!(
            total <= MAX_FILE_BYTES * RETAINED_FILES as u64,
            "the sink holds {total} bytes across {RETAINED_FILES} files"
        );
        _ = fs::remove_dir_all(&directory);
    }
}
