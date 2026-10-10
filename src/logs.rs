use std::{io, io::Write as _, os::unix::process::CommandExt, path::PathBuf, process::Command};

use clap::Args;

use crate::platform::service::Service;

#[derive(Clone, Debug, Args)]
pub struct LogArgs {
    /// Continues streaming new output; Ctrl-C stops the reader, not the daemon.
    #[arg(short, long)]
    follow: bool,

    /// Lines to read from each stream before following (all, or a nonnegative integer).
    #[arg(short = 'n', long, default_value = "all", value_parser = parse_tail)]
    tail: String,

    /// Only records at or after this instant (RFC 3339, or a date for midnight UTC).
    #[arg(long, value_parser = parse_instant)]
    since: Option<chrono::DateTime<chrono::Utc>>,

    /// Only records before this instant.
    #[arg(long, value_parser = parse_instant)]
    until: Option<chrono::DateTime<chrono::Utc>>,

    /// Only records at this level or above (error, warn, info, debug, trace).
    #[arg(long, value_parser = parse_level)]
    level: Option<tracing::Level>,

    /// Only records from this run id.
    #[arg(long)]
    run: Option<String>,

    /// Emit each record as the JSON line the sink stores, rather than rendering it.
    #[arg(long)]
    json: bool,
}

impl LogArgs {
    /// Whether the read asks for something the streaming path cannot answer.
    ///
    /// A filter, a run selection or `--json` are questions about what is already
    /// written; following asks what appears next, which is a different question
    /// and stays with `/usr/bin/tail`.
    fn is_query(&self) -> bool {
        self.since.is_some()
            || self.until.is_some()
            || self.level.is_some()
            || self.run.is_some()
            || self.json
    }
}

/// Parses an instant in UTC: RFC 3339 with an offset, or a date for midnight.
///
/// A date alone is accepted because "what happened on Tuesday" is the common
/// question, and its answer should not require spelling a time out.
fn parse_instant(value: &str) -> Result<chrono::DateTime<chrono::Utc>, String> {
    if let Ok(instant) = chrono::DateTime::parse_from_rfc3339(value) {
        return Ok(instant.with_timezone(&chrono::Utc));
    }
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(|date| date.and_hms_opt(0, 0, 0).expect("midnight is a valid time"))
        .map(|naive| naive.and_utc())
        .map_err(|_| {
            format!(
                "expected RFC 3339 (2026-10-10T14:16:21Z) or a date (2026-10-10), got {value:?}"
            )
        })
}

/// Parses a level name, case-insensitively.
fn parse_level(value: &str) -> Result<tracing::Level, String> {
    value
        .parse()
        .map_err(|_| format!("expected one of error, warn, info, debug, trace; got {value:?}"))
}

fn parse_tail(value: &str) -> Result<String, String> {
    if value == "all" {
        return Ok("+1".into());
    }
    value
        .parse::<u64>()
        .map(|count| count.to_string())
        .map_err(|_| "expected 'all' or a nonnegative integer".into())
}

pub fn run(service: &Service, args: &LogArgs) -> io::Result<()> {
    // The sink is where the daemon writes, so it comes first: a foreground run
    // and a launchd run are read from the same place. The launchd capture is
    // still consulted, because it also holds what the daemon wrote before the
    // sink existed and anything it printed to stderr outside the log records.
    let sink_paths = crate::log_store::state_directory()
        .ok()
        .map(|directory| existing_log_paths(sink_files(&directory)))
        .transpose()?
        .unwrap_or_default();
    let capture_paths = existing_log_paths(service.log_paths()?)?;
    let mut every_path = sink_paths.clone();
    every_path.extend(capture_paths.iter().cloned());
    let _ = &capture_paths;
    deduplicate(&mut every_path);
    if every_path.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, no_logs_message()));
    }
    if !args.follow {
        every_path.retain(|path| path.exists());
    }
    if every_path.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, no_logs_message()));
    }

    // Following, and a read that asks for nothing in particular, both stay with
    // /usr/bin/tail: following asks what appears next, which tail answers well,
    // and a filterless read must keep the output it has always produced.
    if args.follow || !args.is_query() {
        // exec preserves tail's exit status and signal handling without an orphaned follower.
        return Err(tail_command(&every_path, args).exec());
    }

    // A query answers about records, so it reads the sink alone. The launchd
    // capture holds what was never a record — a panic trace, or stray CLI output
    // from before the sink existed — and appending it would make every bound a
    // lie: `--tail 2` would print two records and then however many lines the
    // capture happened to hold. The unfiltered path above still shows both.
    let mut records = read_sink_records(&sink_paths)?;
    if let Some(since) = args.since {
        records.retain(|record| record.timestamp >= since);
    }
    if let Some(until) = args.until {
        records.retain(|record| record.timestamp < until);
    }
    if let Some(level) = args.level {
        records.retain(|record| record.at_least(level));
    }
    if let Some(run) = &args.run {
        records.retain(|record| record.run_id.as_deref() == Some(run.as_str()));
    }
    let records = tail_records(records, tail_count(&args.tail));

    let mut out = io::stdout().lock();
    for record in &records {
        if args.json {
            writeln!(out, "{}", record.text)?;
        } else {
            writeln!(out, "{}", record.render())?;
        }
    }
    out.flush()
}

/// The `--tail` value as a bound on the merged stream; `None` means all.
fn tail_count(tail: &str) -> Option<u64> {
    match tail {
        "+1" => None,
        count => count.parse().ok(),
    }
}

/// Every file the sink may hold, oldest rotation first.
fn sink_files(directory: &std::path::Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for index in (1..crate::log_store::RETAINED_FILES).rev() {
        files.push(directory.join(format!("spool.{index}.log")));
    }
    files.push(directory.join("spool.log"));
    files
}

fn no_logs_message() -> &'static str {
    "no log sink and no captured service output found; the daemon has not run yet, or its log directory is not readable"
}

/// Keeps the first of each path, so a file the two sources share is read once.
fn deduplicate(paths: &mut Vec<PathBuf>) {
    let mut seen = std::collections::HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
}

fn existing_log_paths(paths: Vec<PathBuf>) -> io::Result<Vec<PathBuf>> {
    let mut existing = Vec::new();
    for path in paths {
        match path.metadata() {
            Ok(metadata) if metadata.is_file() => existing.push(path),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("not a log file: {}", path.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", path.display()),
                ));
            }
        }
    }
    Ok(existing)
}

/// One record the sink stored, parsed back so it can be filtered and re-rendered.
#[derive(Debug)]
struct Record {
    /// The line exactly as the sink holds it, which is what `--json` emits.
    text: String,
    /// When it happened, for ordering and for the time window.
    timestamp: chrono::DateTime<chrono::Utc>,
    level: tracing::Level,
    run_id: Option<String>,
}

impl Record {
    /// Parses one line of the sink.
    ///
    /// `None` means "not a record this reader understands" — a crash mid-write
    /// leaves a truncated tail, and a line from somewhere else is not an error.
    /// A line that *is* one of ours but from a different schema is not `None`;
    /// that is [`unknown_schema`]'s to report, because guessing at a format is
    /// how a log silently becomes wrong.
    fn parse(line: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        if value.get("schema")?.as_u64()? != u64::from(crate::log_store::RECORD_SCHEMA) {
            return None;
        }
        let timestamp = chrono::DateTime::parse_from_rfc3339(value.get("timestamp")?.as_str()?)
            .ok()?
            .with_timezone(&chrono::Utc);
        let level = value.get("level")?.as_str()?.parse().ok()?;
        let run_id = value
            .get("fields")
            .and_then(|fields| fields.get("run_id"))
            .and_then(|run| run.as_str())
            .map(str::to_owned);
        Some(Self {
            text: line.trim_end().to_owned(),
            timestamp,
            level,
            run_id,
        })
    }

    /// The rendering a reader sees without `--json`.
    fn render(&self) -> String {
        let value: serde_json::Value =
            serde_json::from_str(&self.text).unwrap_or(serde_json::Value::Null);
        let Some(fields) = value.get("fields") else {
            return self.text.clone();
        };
        let mut line = format!(
            "{} {:>5} {}:",
            self.timestamp.to_rfc3339(),
            self.level.as_str(),
            value
                .get("target")
                .and_then(|t| t.as_str())
                .unwrap_or("spool"),
        );
        if let Some(message) = fields.get("message").and_then(|m| m.as_str()) {
            line.push(' ');
            line.push_str(message);
        }
        for (name, value) in fields.as_object().into_iter().flatten() {
            if name == "message" {
                continue;
            }
            line.push(' ');
            line.push_str(name);
            line.push('=');
            line.push_str(&value.to_string());
        }
        if let Some(filename) = value.get("filename").and_then(|f| f.as_str()) {
            let line_number = value
                .get("line_number")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            line.push_str(" (");
            line.push_str(filename);
            line.push(':');
            line.push_str(&line_number.to_string());
            line.push(')');
        }
        line
    }

    /// Whether this record is at least as severe as `floor`.
    ///
    /// `tracing::Level` orders by verbosity — `ERROR` sorts *below* `INFO` — so
    /// "at least this level" is `<=`, not the `>=` the name suggests.
    fn at_least(&self, floor: tracing::Level) -> bool {
        self.level <= floor
    }
}

/// Reports a line that is one of ours but from a schema this reader does not know.
///
/// Refusing beats guessing: a reader that interprets an unknown field layout as
/// the one it knows produces a plausible, wrong log.
fn unknown_schema(line: &str) -> io::Result<()> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return Ok(());
    };
    match value.get("schema").and_then(serde_json::Value::as_u64) {
        Some(found) if found != u64::from(crate::log_store::RECORD_SCHEMA) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the log sink holds schema {found}, and this reader understands schema {}",
                crate::log_store::RECORD_SCHEMA
            ),
        )),
        _ => Ok(()),
    }
}

/// Reads every record the sink holds, in the order they were written.
///
/// The files are the retained segments, oldest rotation first and the live file
/// last; each is append-only, so concatenating them in that order is already the
/// history. The sort below makes the order explicit rather than relying on the
/// rotation having happened at a record boundary.
fn read_sink_records(paths: &[PathBuf]) -> io::Result<Vec<Record>> {
    let mut records = Vec::new();
    for path in paths {
        let contents = match std::fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for line in contents.lines() {
            unknown_schema(line)?;
            if let Some(record) = Record::parse(line) {
                records.push(record);
            }
        }
    }
    // Stable, so records sharing an instant keep the order they were written in.
    records.sort_by_key(|record| record.timestamp);
    Ok(records)
}

/// The last `count` records, across every segment rather than per file.
fn tail_records(records: Vec<Record>, count: Option<u64>) -> Vec<Record> {
    match count {
        Some(count) => {
            let count = usize::try_from(count).unwrap_or(usize::MAX);
            let skip = records.len().saturating_sub(count);
            records.into_iter().skip(skip).collect()
        }
        None => records,
    }
}

fn tail_command(paths: &[PathBuf], args: &LogArgs) -> Command {
    let mut command = Command::new("/usr/bin/tail");
    command.args(["-q", "-n", &args.tail]);
    if args.follow {
        // macOS tail -F also reopens a replaced file after log rotation.
        command.arg("-F");
    }
    command.arg("--");
    command.args(paths);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One record line, in the shape the sink writes.
    fn record_line(timestamp: &str, level: &str, message: &str, run_id: Option<&str>) -> String {
        let mut fields = serde_json::Map::new();
        fields.insert("message".into(), message.into());
        if let Some(run) = run_id {
            fields.insert("run_id".into(), run.into());
        }
        serde_json::json!({
            "schema": crate::log_store::RECORD_SCHEMA,
            "timestamp": timestamp,
            "level": level,
            "fields": serde_json::Value::Object(fields),
            "target": "spool::test",
            "filename": "src/test.rs",
            "line_number": 1,
        })
        .to_string()
    }

    /// A sink segment on disk, so the reader is driven through the filesystem
    /// rather than through a path it would never take.
    fn segment(directory: &std::path::Path, name: &str, lines: &[String]) -> PathBuf {
        let path = directory.join(name);
        let mut file = std::fs::File::create(&path).expect("segment opens");
        for line in lines {
            writeln!(file, "{line}").expect("segment writes");
        }
        path
    }

    fn test_directory(name: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("spool-logs-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("directory opens");
        directory
    }

    /// A date alone is the common question, so it must parse without a time.
    #[test]
    fn a_date_alone_parses_as_midnight_utc() {
        let parsed = parse_instant("2026-10-10").expect("a date is an instant");
        assert_eq!(
            parsed,
            chrono::DateTime::parse_from_rfc3339("2026-10-10T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc)
        );
    }

    /// An offset is honoured rather than ignored: the same instant written two
    /// ways must compare equal, or a window would silently shift by the offset.
    #[test]
    fn an_offset_is_converted_rather_than_ignored() {
        let utc = parse_instant("2026-10-10T00:00:00Z").expect("parses");
        let offset = parse_instant("2026-10-10T02:00:00+02:00").expect("parses");
        assert_eq!(utc, offset);
    }

    #[test]
    fn nonsense_is_refused_with_a_readable_message() {
        let error = parse_instant("last tuesday").expect_err("not an instant");
        assert!(
            error.contains("RFC 3339") && error.contains("last tuesday"),
            "{error}"
        );
    }

    /// The retained segments are separate files written at different moments, so
    /// reading them in file order would interleave two runs' records wrongly.
    #[test]
    fn records_are_ordered_across_segments() {
        let directory = test_directory("order");
        let older = segment(
            &directory,
            "spool.1.log",
            &[
                record_line("2026-10-10T01:00:00Z", "INFO", "first", Some("run-1")),
                record_line("2026-10-10T03:00:00Z", "INFO", "third", Some("run-1")),
            ],
        );
        let newer = segment(
            &directory,
            "spool.log",
            &[
                record_line("2026-10-10T02:00:00Z", "INFO", "second", Some("run-2")),
                record_line("2026-10-10T04:00:00Z", "INFO", "fourth", Some("run-2")),
            ],
        );
        let records = read_sink_records(&[older, newer]).expect("records read");
        let messages = records.iter().map(Record::render).collect::<Vec<_>>();
        assert!(
            messages[0].contains("first")
                && messages[1].contains("second")
                && messages[2].contains("third")
                && messages[3].contains("fourth"),
            "the merged stream is in time order: {messages:?}"
        );
        _ = std::fs::remove_dir_all(&directory);
    }

    /// `--tail` bounds the merged stream, not each file: the last two records
    /// overall, not the last two of every segment.
    #[test]
    fn tail_bounds_the_merged_stream_rather_than_each_file() {
        let directory = test_directory("tail");
        let older = segment(
            &directory,
            "spool.1.log",
            &[
                record_line("2026-10-10T01:00:00Z", "INFO", "first", None),
                record_line("2026-10-10T02:00:00Z", "INFO", "second", None),
            ],
        );
        let newer = segment(
            &directory,
            "spool.log",
            &[
                record_line("2026-10-10T03:00:00Z", "INFO", "third", None),
                record_line("2026-10-10T04:00:00Z", "INFO", "fourth", None),
            ],
        );
        let records = tail_records(read_sink_records(&[older, newer]).unwrap(), Some(2));
        assert_eq!(records.len(), 2, "two records, not four");
        assert!(records[0].render().contains("third"));
        assert!(records[1].render().contains("fourth"));
        _ = std::fs::remove_dir_all(&directory);
    }

    /// A restart puts two runs in one history; selecting one must not bleed into
    /// the other, which is what makes a run boundary readable at all.
    #[test]
    fn run_selection_isolates_one_run_across_a_restart() {
        let directory = test_directory("run");
        let path = segment(
            &directory,
            "spool.log",
            &[
                record_line("2026-10-10T01:00:00Z", "INFO", "before", Some("run-1")),
                record_line("2026-10-10T02:00:00Z", "INFO", "second run", Some("run-2")),
            ],
        );
        let records = read_sink_records(&[path]).unwrap();
        let selected: Vec<_> = records
            .iter()
            .filter(|record| record.run_id.as_deref() == Some("run-2"))
            .map(Record::render)
            .collect();
        assert_eq!(selected.len(), 1);
        assert!(selected[0].contains("second run"), "{selected:?}");
        _ = std::fs::remove_dir_all(&directory);
    }

    /// A crash mid-write leaves a truncated tail; it must be skipped, not abort
    /// the read of everything that was written before it.
    #[test]
    fn a_truncated_last_line_is_skipped_not_fatal() {
        let directory = test_directory("truncated");
        let path = segment(
            &directory,
            "spool.log",
            &[record_line("2026-10-10T01:00:00Z", "INFO", "whole", None)],
        );
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("segment reopens");
        write!(file, "{{\"schema\":1,\"timestamp\":\"2026-10-10T02").expect("partial write");
        drop(file);
        let records = read_sink_records(&[path]).expect("the read survives");
        assert_eq!(records.len(), 1);
        assert!(records[0].render().contains("whole"));
        _ = std::fs::remove_dir_all(&directory);
    }

    /// A record from a schema this reader does not know must be refused, because
    /// guessing at a field layout is how a log becomes plausibly wrong.
    #[test]
    fn an_unknown_schema_is_refused_rather_than_guessed_at() {
        let directory = test_directory("schema");
        let path = segment(
            &directory,
            "spool.log",
            &[record_line("2026-10-10T01:00:00Z", "INFO", "whole", None)],
        );
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({"schema": 2, "timestamp": "x", "level": "INFO"})
        )
        .unwrap();
        drop(file);
        let error = read_sink_records(&[path]).expect_err("a foreign schema is refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("schema 2"), "{error}");
        _ = std::fs::remove_dir_all(&directory);
    }

    /// `tracing::Level` orders by verbosity, so "at least this level" is `<=`:
    /// ERROR sorts below INFO, which is the opposite of what the name suggests.
    #[test]
    fn the_level_filter_keeps_the_severe_end() {
        let directory = test_directory("level");
        let path = segment(
            &directory,
            "spool.log",
            &[
                record_line("2026-10-10T01:00:00Z", "ERROR", "boom", None),
                record_line("2026-10-10T02:00:00Z", "WARN", "hmm", None),
                record_line("2026-10-10T03:00:00Z", "DEBUG", "detail", None),
            ],
        );
        let records = read_sink_records(&[path]).unwrap();
        let at_info = records
            .iter()
            .filter(|record| record.at_least(tracing::Level::INFO))
            .count();
        assert_eq!(at_info, 2, "ERROR and WARN, but not DEBUG");
        let at_warn = records
            .iter()
            .filter(|record| record.at_least(tracing::Level::WARN))
            .count();
        assert_eq!(at_warn, 2, "WARN and ERROR");
        _ = std::fs::remove_dir_all(&directory);
    }

    /// A record renders with the identity a reader needs, and `--json` emits the
    /// line exactly as the sink holds it.
    #[test]
    fn rendering_keeps_the_identity_and_json_keeps_the_line() {
        let line = record_line("2026-10-10T01:00:00Z", "INFO", "starting", Some("run-9"));
        let record = Record::parse(&line).expect("parses");
        let rendered = record.render();
        assert!(rendered.contains("INFO"), "{rendered}");
        assert!(rendered.contains("spool::test"), "{rendered}");
        assert!(rendered.contains("starting"), "{rendered}");
        // A string field renders quoted, which is what tracing's own compact
        // formatter does; a bare value would read as two fields.
        assert!(rendered.contains("run_id=\"run-9\""), "{rendered}");
        assert!(rendered.contains("src/test.rs:1"), "{rendered}");
        assert_eq!(record.text, line.trim_end());
    }

    /// A read that asks for nothing must still go to the streaming path, so the
    /// default output is unchanged by the query existing at all.
    #[test]
    fn a_filterless_read_is_not_a_query() {
        let args = LogArgs {
            follow: false,
            tail: "+1".into(),
            since: None,
            until: None,
            level: None,
            run: None,
            json: false,
        };
        assert!(!args.is_query());
        let json_args = LogArgs {
            json: true,
            ..args.clone()
        };
        assert!(json_args.is_query());
        let run_args = LogArgs {
            run: Some("run-1".into()),
            ..args.clone()
        };
        assert!(run_args.is_query());
        let since_args = LogArgs {
            since: Some(parse_instant("2026-10-10").unwrap()),
            ..args.clone()
        };
        assert!(since_args.is_query());
        // Following is not a query either: it asks what appears next.
        let follow_args = LogArgs {
            follow: true,
            ..args.clone()
        };
        assert!(!follow_args.is_query());
    }

    /// `--tail all` is not a bound; `+1` is how `tail` spells it.
    #[test]
    fn tail_count_treats_all_as_no_bound() {
        assert_eq!(tail_count("+1"), None);
        assert_eq!(tail_count("7"), Some(7));
        assert_eq!(tail_count("nonsense"), None);
    }
    use std::fs;

    #[test]
    fn cli_accepts_defaults_alias_follow_and_tail() {
        let cli = crate::cli::parse_from(["spool", "service", "logs"]).unwrap();
        let crate::cli::Invocation::Service(crate::cli::ServiceCommand::Logs(args)) = cli else {
            panic!("expected log command");
        };
        assert!(!args.follow);
        assert_eq!(args.tail, "+1");
        let cli =
            crate::cli::parse_from(["spool", "service", "logs", "-f", "--tail", "0"]).unwrap();
        let crate::cli::Invocation::Service(crate::cli::ServiceCommand::Logs(args)) = cli else {
            panic!("expected log command");
        };
        assert!(args.follow);
        assert_eq!(args.tail, "0");
        assert!(crate::cli::parse_from(["spool", "service", "logs", "--tail", "oops"]).is_err());
        assert!(crate::cli::parse_from(["spool", "service", "logs", "--tail=-1"]).is_err());
    }

    #[test]
    fn snapshot_reads_all_or_last_lines_without_headers() {
        let path = std::env::temp_dir().join(format!("spool-log-{}", uuid::Uuid::new_v4()));
        fs::write(&path, b"first\nsecond\nthird\n").unwrap();
        let _cleanup = scopeguard::guard(path.clone(), |path| {
            let _ = fs::remove_file(path);
        });
        for (tail, expected) in [
            ("all", "first\nsecond\nthird\n"),
            ("1", "third\n"),
            ("0", ""),
        ] {
            let output = tail_command(
                std::slice::from_ref(&path),
                &LogArgs {
                    follow: false,
                    tail: parse_tail(tail).unwrap(),
                    since: None,
                    until: None,
                    level: None,
                    run: None,
                    json: false,
                },
            )
            .output()
            .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, expected.as_bytes());
            assert!(output.stderr.is_empty());
        }
    }

    #[test]
    fn snapshot_skips_absent_streams_but_rejects_directories() {
        let dir = std::env::temp_dir().join(format!("spool-log-paths-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let _cleanup = scopeguard::guard(dir.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let missing = dir.join("missing");
        assert!(
            existing_log_paths(vec![missing.clone()])
                .unwrap()
                .is_empty()
        );
        let path = dir.join("stderr.log");
        fs::write(&path, b"error\n").unwrap();
        assert_eq!(
            existing_log_paths(vec![missing, path.clone()]).unwrap(),
            vec![path]
        );
        assert_eq!(
            existing_log_paths(vec![dir]).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn follow_reads_appends_and_reopens_rotated_file() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::Stdio;
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("spool-follow-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let _cleanup = scopeguard::guard(dir.clone(), |dir| {
            let _ = fs::remove_dir_all(dir);
        });
        let path = dir.join("current.log");
        fs::write(&path, b"ready\n").unwrap();
        let child = tail_command(
            std::slice::from_ref(&path),
            &LogArgs {
                follow: true,
                tail: "+1".into(),
                since: None,
                until: None,
                level: None,
                run: None,
                json: false,
            },
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        let mut child = scopeguard::guard(child, |mut child| {
            let _ = child.kill();
            let _ = child.wait();
        });
        let stdout = child.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let next = || receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(next(), "ready");
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"appended\n").unwrap();
        assert_eq!(next(), "appended");
        fs::rename(&path, dir.join("previous.log")).unwrap();
        fs::write(&path, b"rotated\n").unwrap();
        assert_eq!(next(), "rotated");
        drop(child);
        reader.join().unwrap();
    }

    /// The sink's rotations are listed oldest first and the live file last, so a
    /// reader that tails all of them sees history in order.
    #[test]
    fn the_sink_files_are_listed_oldest_first() {
        let directory = std::path::Path::new("/var/log/spool");
        let files = super::sink_files(directory);
        assert_eq!(
            files
                .last()
                .map(|path| path.file_name().unwrap().to_str().unwrap()),
            Some("spool.log"),
            "the live file comes last"
        );
        assert_eq!(
            files
                .first()
                .map(|path| path.file_name().unwrap().to_str().unwrap()),
            Some("spool.4.log"),
            "the oldest rotation comes first"
        );
        assert_eq!(files.len(), crate::log_store::RETAINED_FILES);
    }

    /// A file the two sources both name must be read once: `tail` given the same
    /// path twice prints its contents twice, which would double every line a
    /// launchd-captured stderr and the sink both hold.
    #[test]
    fn a_path_both_sources_name_is_read_once() {
        let shared = std::path::PathBuf::from("/var/log/shared.log");
        let mut paths = vec![
            shared.clone(),
            std::path::PathBuf::from("/var/log/other.log"),
        ];
        paths.push(shared.clone());
        super::deduplicate(&mut paths);
        assert_eq!(
            paths,
            vec![
                shared.clone(),
                std::path::PathBuf::from("/var/log/other.log")
            ],
            "the shared path survives once, in its first position"
        );
    }

    /// Neither source is a hard error on its own: what matters is that something
    /// was found, and the message says both places were looked at.
    #[test]
    fn the_message_names_both_places_a_log_could_be() {
        let message = super::no_logs_message();
        assert!(
            message.contains("log sink") && message.contains("captured service output"),
            "{message}"
        );
    }
}
