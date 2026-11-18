use spool_domain::WindowSpaceMoveOutcome;
use spool_window_space_worker_protocol::{
    MAX_PROTOCOL_BYTES, WorkerOutcome, WorkerReply, WorkerState,
};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_CHANNEL_CAPACITY: usize = 16;
const READER_FINALIZATION_TIMEOUT: Duration = Duration::from_millis(250);

#[cfg(test)]
const DELAYED_STDOUT_READER_MARKER: &str = "__SPOOL_TEST_DELAY_STDOUT__";

#[cfg(test)]
static DELAYED_STDOUT_READER_HOOK: std::sync::Mutex<
    Option<std::sync::Arc<DelayedStdoutReaderHook>>,
> = std::sync::Mutex::new(None);

#[cfg(test)]
struct DelayedStdoutReaderHook {
    started_sender: SyncSender<()>,
    started_receiver: std::sync::Mutex<Receiver<()>>,
    release_sender: SyncSender<()>,
    release_receiver: std::sync::Mutex<Receiver<()>>,
    reaped_sender: mpsc::Sender<()>,
    reaped_receiver: std::sync::Mutex<Receiver<()>>,
}

#[cfg(test)]
struct DelayedStdoutReaderHookGuard(std::sync::Arc<DelayedStdoutReaderHook>);

#[cfg(test)]
impl DelayedStdoutReaderHookGuard {
    fn install() -> Self {
        let (started_sender, started_receiver) = mpsc::sync_channel(0);
        let (release_sender, release_receiver) = mpsc::sync_channel(0);
        let (reaped_sender, reaped_receiver) = mpsc::channel();
        let hook = std::sync::Arc::new(DelayedStdoutReaderHook {
            started_sender,
            started_receiver: std::sync::Mutex::new(started_receiver),
            release_sender,
            release_receiver: std::sync::Mutex::new(release_receiver),
            reaped_sender,
            reaped_receiver: std::sync::Mutex::new(reaped_receiver),
        });
        *DELAYED_STDOUT_READER_HOOK.lock().unwrap() = Some(hook.clone());
        Self(hook)
    }

    fn wait_until_stdout_blocked(&self) {
        self.0
            .started_receiver
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .expect("stdout reader reached the delay hook");
    }

    fn wait_until_process_reaped(&self) {
        self.0
            .reaped_receiver
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .expect("worker process was killed and reaped");
    }

    fn release_stdout(&self) {
        self.0.release_sender.send(()).unwrap();
    }
}

#[cfg(test)]
impl Drop for DelayedStdoutReaderHookGuard {
    fn drop(&mut self) {
        *DELAYED_STDOUT_READER_HOOK.lock().unwrap() = None;
    }
}

#[derive(Default)]
struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
    read_failed: bool,
}

enum OutputEvent {
    Stdout(Vec<u8>),
    StdoutFinished { truncated: bool, read_failed: bool },
    StderrFinished,
}

struct OutputCollector {
    receiver: Receiver<OutputEvent>,
    captured: CapturedOutput,
    stdout_finished: bool,
    stderr_finished: bool,
}

impl OutputCollector {
    fn new(receiver: Receiver<OutputEvent>) -> Self {
        Self {
            receiver,
            captured: CapturedOutput::default(),
            stdout_finished: false,
            stderr_finished: false,
        }
    }

    fn drain_available(&mut self) {
        while let Ok(event) = self.receiver.try_recv() {
            self.apply(event);
        }
    }

    fn wait_for_event_until(&mut self, deadline: Instant) -> bool {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        match self.receiver.recv_timeout(deadline - now) {
            Ok(event) => {
                self.apply(event);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                self.stdout_finished = true;
                self.stderr_finished = true;
                true
            }
        }
    }

    fn is_finished(&self) -> bool {
        self.stdout_finished && self.stderr_finished
    }

    fn wait_for_readers_after_reap(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            self.drain_available();
            if self.is_finished() {
                return;
            }
            if !self.wait_for_event_until(deadline) && Instant::now() >= deadline {
                return;
            }
        }
    }

    fn apply(&mut self, event: OutputEvent) {
        match event {
            OutputEvent::Stdout(bytes) => self.captured.bytes.extend_from_slice(&bytes),
            OutputEvent::StdoutFinished {
                truncated,
                read_failed,
            } => {
                self.captured.truncated = truncated;
                self.captured.read_failed = read_failed;
                self.stdout_finished = true;
            }
            OutputEvent::StderrFinished => self.stderr_finished = true,
        }
    }

    fn classify(&self, status_success: bool) -> WorkerOutcome {
        classify_output(&self.captured, status_success)
    }
}

pub(super) fn supervise_command(
    command: &mut Command,
    request: &[u8],
    timeout: Duration,
) -> WindowSpaceMoveOutcome {
    let deadline = Instant::now() + timeout;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let Ok(mut child) = command.spawn() else {
        return WindowSpaceMoveOutcome::Failed;
    };
    let Some(mut stdin) = child.stdin.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let request = request.to_vec();
    let _writer = thread::spawn(move || {
        use std::io::Write;
        stdin.write_all(&request).is_ok()
    });
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let Some(stderr) = child.stderr.take() else {
        kill_and_reap(&mut child);
        return WindowSpaceMoveOutcome::Failed;
    };
    let (sender, receiver) = mpsc::sync_channel(OUTPUT_CHANNEL_CAPACITY);
    let stdout_sender = sender.clone();
    let _stdout_reader = thread::spawn(move || capture_stdout(stdout, stdout_sender));
    let _stderr_reader = thread::spawn(move || drain_stderr(stderr, sender));

    let mut status = None;
    let mut output = OutputCollector::new(receiver);
    let mut timed_out = false;
    loop {
        output.drain_available();
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit_status)) => status = Some(exit_status),
                Ok(None) => {}
                Err(_) => {
                    timed_out = true;
                    break;
                }
            }
        }
        if status.is_some() && output.is_finished() {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        output.wait_for_event_until((now + Duration::from_millis(5)).min(deadline));
    }

    if timed_out || status.is_none() || !output.is_finished() {
        kill_and_reap(&mut child);
        output.wait_for_readers_after_reap(READER_FINALIZATION_TIMEOUT);
    }

    let success =
        status.is_some_and(|status| status.success()) && !timed_out && output.is_finished();
    map_outcome(output.classify(success))
}

fn kill_and_reap(child: &mut std::process::Child) {
    let process_group = -(child.id() as i32);
    if unsafe { libc::kill(process_group, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
    #[cfg(test)]
    notify_delayed_stdout_reader_reaped();
}

#[cfg(test)]
fn delay_stdout_reader_for_test(buffer: &mut [u8], count: usize) -> usize {
    let marker = DELAYED_STDOUT_READER_MARKER.as_bytes();
    if count < marker.len() || &buffer[..marker.len()] != marker {
        return count;
    }
    let hook = DELAYED_STDOUT_READER_HOOK.lock().unwrap().as_ref().cloned();
    let Some(hook) = hook else {
        return count;
    };
    hook.started_sender.send(()).unwrap();
    hook.release_receiver.lock().unwrap().recv().unwrap();
    buffer.copy_within(marker.len()..count, 0);
    count - marker.len()
}

#[cfg(test)]
fn notify_delayed_stdout_reader_reaped() {
    let hook = DELAYED_STDOUT_READER_HOOK.lock().unwrap().as_ref().cloned();
    if let Some(hook) = hook {
        hook.reaped_sender.send(()).unwrap();
    }
}

fn capture_stdout(mut reader: impl Read, sender: SyncSender<OutputEvent>) {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut truncated = false;
    let mut read_failed = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let count = {
                    #[cfg(test)]
                    {
                        delay_stdout_reader_for_test(&mut buffer, count)
                    }
                    #[cfg(not(test))]
                    {
                        count
                    }
                };
                let remaining = MAX_PROTOCOL_BYTES.saturating_sub(bytes.len());
                if count > remaining {
                    if remaining > 0 {
                        bytes.extend_from_slice(&buffer[..remaining]);
                        if sender
                            .send(OutputEvent::Stdout(buffer[..remaining].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                    truncated = true;
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if sender
                    .send(OutputEvent::Stdout(buffer[..count].to_vec()))
                    .is_err()
                {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                read_failed = true;
                break;
            }
        }
    }
    let _ = sender.send(OutputEvent::StdoutFinished {
        truncated,
        read_failed,
    });
}

fn drain_stderr(mut reader: impl Read, sender: SyncSender<OutputEvent>) {
    let mut buffer = [0_u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = sender.send(OutputEvent::StderrFinished);
}

fn classify_output(output: &CapturedOutput, status_success: bool) -> WorkerOutcome {
    let mut state = WorkerState::new();
    if output.truncated || output.read_failed {
        state.reject_protocol();
    }
    for line in output
        .bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Ok(reply) = WorkerReply::decode(line) else {
            state.reject_protocol();
            break;
        };
        if state.apply(reply.event).is_err() {
            break;
        }
    }
    state.finish(status_success)
}

fn map_outcome(outcome: WorkerOutcome) -> WindowSpaceMoveOutcome {
    match outcome {
        WorkerOutcome::Dispatched => WindowSpaceMoveOutcome::Dispatched,
        WorkerOutcome::Unsupported => WindowSpaceMoveOutcome::Unsupported,
        WorkerOutcome::Failed => WindowSpaceMoveOutcome::Failed,
        WorkerOutcome::Indeterminate => WindowSpaceMoveOutcome::Indeterminate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn spawn_failure_is_failed_without_killing_the_caller() {
        let mut command = Command::new("/definitely/missing/spool-worker");

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_millis(100),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
        // Reaching this assertion proves the process supervising the worker survived.
        assert!(std::process::id() > 0);
    }

    #[test]
    fn clean_preflight_rejection_is_unsupported() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"unsupported\"}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn started_then_failure_is_indeterminate_without_legacy_fallback() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n%s\\n' '{\"version\":1,\"event\":\"started\"}' '{\"version\":1,\"event\":\"failed\",\"reason\":\"dispatcher failed\"}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
    }

    #[test]
    fn started_then_dispatched_is_reported_as_dispatched() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n%s\\n' '{\"version\":1,\"event\":\"started\"}' '{\"version\":1,\"event\":\"dispatched\"}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
    }

    #[test]
    fn clean_pre_dispatch_failure_is_failed() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"failed\",\"reason\":\"prepare failed\"}'; exit 1",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
    }

    #[test]
    fn malformed_protocol_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n%s\\n' '{\"version\":1,\"event\":\"started\"}' '{bad}'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn invalid_utf8_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; printf '\\377\\n'",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn invalid_utf8_before_started_is_failed() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "cat >/dev/null; printf '\\377\\n'"]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Failed);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn signal_after_started_is_indeterminate_without_killing_the_caller() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; kill -SEGV $$",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(1),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        // Reaching this assertion proves the caller survived a worker signal.
        assert!(std::process::id() > 0);
    }

    #[test]
    fn timeout_after_started_kills_and_reaps_the_worker() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; sleep 5; printf '%s\\n' '{\"version\":1,\"event\":\"dispatched\"}'",
        ]);
        let started = Instant::now();

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_millis(150),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(std::process::id() > 0);
    }

    #[test]
    fn delayed_started_output_is_collected_after_real_reap() {
        let hook = DelayedStdoutReaderHookGuard::install();
        let mut command = Command::new("/bin/sh");
        let started_line = format!(
            "{}{{\"version\":1,\"event\":\"started\"}}\n",
            DELAYED_STDOUT_READER_MARKER
        );
        command.args([
            "-c",
            &format!("cat >/dev/null; printf '%s' '{started_line}'; sleep 5"),
        ]);
        let started = Instant::now();
        let supervisor = thread::spawn(move || {
            supervise_command(
                &mut command,
                br#"{"version":1,"space":8,"windows":[1,2]}"#,
                Duration::from_millis(150),
            )
        });

        hook.wait_until_stdout_blocked();
        hook.wait_until_process_reaped();
        hook.release_stdout();
        let outcome = supervisor.join().unwrap();

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(std::process::id() > 0);
    }

    #[test]
    fn exited_worker_with_pipe_holder_is_bounded_by_the_hard_timeout() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; sleep 5 & exit 0",
        ]);
        let started = Instant::now();

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_millis(150),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(started.elapsed() < Duration::from_secs(1));
        // Reaching this assertion proves the pipe holder did not take down the caller.
        assert!(std::process::id() > 0);
    }

    #[test]
    fn oversized_stdout_after_started_is_indeterminate() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\000' a",
        ]);

        let outcome = supervise_command(
            &mut command,
            br#"{"version":1,"space":8,"windows":[1,2]}"#,
            Duration::from_secs(2),
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Indeterminate);
        assert!(std::process::id() > 0);
    }

    #[test]
    fn full_window_batch_is_passed_to_one_worker_request() {
        let request_path = temp_path("request");
        let request = spool_window_space_worker_protocol::WorkerRequest::new(8, vec![41, 7, 99])
            .expect("valid batch")
            .encode()
            .expect("encode request");
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "cat > \"$1\"; printf '%s\\n' '{\"version\":1,\"event\":\"unsupported\"}'",
            "spool-worker-test",
            request_path.to_str().unwrap(),
        ]);

        let outcome = supervise_command(&mut command, &request, Duration::from_secs(1));

        assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
        let captured = spool_window_space_worker_protocol::WorkerRequest::decode(
            &fs::read(&request_path).unwrap(),
        )
        .unwrap();
        assert_eq!(captured.version, 1);
        assert_eq!(captured.space, 8);
        assert_eq!(captured.windows, vec![41, 7, 99]);
        let _ = fs::remove_file(request_path);
    }

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "spool-window-worker-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
}
