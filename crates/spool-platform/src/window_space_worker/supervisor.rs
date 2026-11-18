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
    let mut stdout = CapturedOutput::default();
    let mut stdout_finished = false;
    let mut stderr_finished = false;
    let mut timed_out = false;
    loop {
        finish_output_after_reap(
            &receiver,
            &mut stdout,
            &mut stdout_finished,
            &mut stderr_finished,
        );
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
        if status.is_some() && stdout_finished && stderr_finished {
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            timed_out = true;
            break;
        }
        match receiver.recv_timeout((deadline - now).min(Duration::from_millis(5))) {
            Ok(event) => apply_output_event(
                event,
                &mut stdout,
                &mut stdout_finished,
                &mut stderr_finished,
            ),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                stdout_finished = true;
                stderr_finished = true;
                break;
            }
        }
    }

    if timed_out || status.is_none() || !stdout_finished || !stderr_finished {
        kill_and_reap(&mut child);
        drain_output_events(
            &receiver,
            &mut stdout,
            &mut stdout_finished,
            &mut stderr_finished,
        );
    }

    let success = status.is_some_and(|status| status.success())
        && !timed_out
        && stdout_finished
        && stderr_finished;
    map_outcome(classify_output(&stdout, success))
}

fn kill_and_reap(child: &mut std::process::Child) {
    let process_group = -(child.id() as i32);
    if unsafe { libc::kill(process_group, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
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

fn drain_output_events(
    receiver: &Receiver<OutputEvent>,
    stdout: &mut CapturedOutput,
    stdout_finished: &mut bool,
    stderr_finished: &mut bool,
) {
    while let Ok(event) = receiver.try_recv() {
        apply_output_event(event, stdout, stdout_finished, stderr_finished);
    }
}

fn finish_output_after_reap(
    receiver: &Receiver<OutputEvent>,
    stdout: &mut CapturedOutput,
    stdout_finished: &mut bool,
    stderr_finished: &mut bool,
) {
    let deadline = Instant::now() + READER_FINALIZATION_TIMEOUT;
    loop {
        drain_output_events(receiver, stdout, stdout_finished, stderr_finished);
        if *stdout_finished && *stderr_finished {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        match receiver.recv_timeout(deadline - now) {
            Ok(event) => apply_output_event(event, stdout, stdout_finished, stderr_finished),
            Err(RecvTimeoutError::Timeout) => return,
            Err(RecvTimeoutError::Disconnected) => {
                *stdout_finished = true;
                *stderr_finished = true;
                return;
            }
        }
    }
}

fn apply_output_event(
    event: OutputEvent,
    stdout: &mut CapturedOutput,
    stdout_finished: &mut bool,
    stderr_finished: &mut bool,
) {
    match event {
        OutputEvent::Stdout(bytes) => stdout.bytes.extend_from_slice(&bytes),
        OutputEvent::StdoutFinished {
            truncated,
            read_failed,
        } => {
            stdout.truncated = truncated;
            stdout.read_failed = read_failed;
            *stdout_finished = true;
        }
        OutputEvent::StderrFinished => *stderr_finished = true,
    }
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
    fn delayed_started_output_is_collected_after_reap() {
        let (sender, receiver) = mpsc::sync_channel(OUTPUT_CHANNEL_CAPACITY);
        let (release_sender, release_receiver) = mpsc::sync_channel(0);
        let producer = thread::spawn(move || {
            release_receiver.recv().expect("collector started");
            sender
                .send(OutputEvent::Stdout(
                    br#"{"version":1,"event":"started"}"#.to_vec(),
                ))
                .expect("started event");
            sender
                .send(OutputEvent::StdoutFinished {
                    truncated: false,
                    read_failed: false,
                })
                .expect("stdout finished");
            sender
                .send(OutputEvent::StderrFinished)
                .expect("stderr finished");
        });
        let collector_started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let collector_started_by_worker = collector_started.clone();
        let collector = thread::spawn(move || {
            let mut stdout = CapturedOutput::default();
            let mut stdout_finished = false;
            let mut stderr_finished = false;
            collector_started_by_worker.store(true, std::sync::atomic::Ordering::Release);
            finish_output_after_reap(
                &receiver,
                &mut stdout,
                &mut stdout_finished,
                &mut stderr_finished,
            );
            (stdout, stdout_finished, stderr_finished)
        });

        while !collector_started.load(std::sync::atomic::Ordering::Acquire) {
            thread::yield_now();
        }
        release_sender.send(()).expect("release producer");
        let (stdout, stdout_finished, stderr_finished) = collector.join().unwrap();
        producer.join().unwrap();

        assert!(stdout_finished);
        assert!(stderr_finished);
        assert_eq!(
            map_outcome(classify_output(&stdout, false)),
            WindowSpaceMoveOutcome::Indeterminate
        );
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
