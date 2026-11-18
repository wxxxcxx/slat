use spool_domain::WindowSpaceMoveOutcome;
use spool_window_space_worker_protocol::{
    MAX_PROTOCOL_BYTES, WorkerOutcome, WorkerReply, WorkerState,
};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
    read_failed: bool,
}

pub(super) fn supervise_command(
    command: &mut Command,
    request: &[u8],
    timeout: Duration,
) -> WindowSpaceMoveOutcome {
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
    let writer = thread::spawn(move || {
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
    let stdout_reader = thread::spawn(move || capture_output(stdout));
    let stderr_reader = thread::spawn(move || capture_output(stderr));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                kill_and_reap(&mut child);
                break failed_exit_status();
            }
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(_) => {
                kill_and_reap(&mut child);
                break failed_exit_status();
            }
        }
    };
    let _ = child.wait();
    let _ = writer.join();
    let stdout = stdout_reader.join().unwrap_or(CapturedOutput {
        bytes: Vec::new(),
        truncated: false,
        read_failed: true,
    });
    let _ = stderr_reader.join();

    map_outcome(classify_output(&stdout, status.success()))
}

fn kill_and_reap(child: &mut std::process::Child) {
    let process_group = -(child.id() as i32);
    if unsafe { libc::kill(process_group, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
}

fn capture_output(mut reader: impl Read) -> CapturedOutput {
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
                    bytes.extend_from_slice(&buffer[..remaining]);
                    truncated = true;
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                read_failed = true;
                break;
            }
        }
    }
    CapturedOutput {
        bytes,
        truncated,
        read_failed,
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

fn failed_exit_status() -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(1 << 8)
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
