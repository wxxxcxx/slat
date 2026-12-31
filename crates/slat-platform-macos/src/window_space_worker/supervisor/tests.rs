use super::hook::{DELAYED_STDOUT_READER_MARKER, DelayedStdoutReaderHookGuard};
use super::supervise_command;
use slat_platform_api::legacy::WindowSpaceMoveOutcome;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;
use std::time::Instant;

#[test]
fn spawn_failure_is_failed_without_killing_the_caller() {
    let mut command = Command::new("/definitely/missing/slat-worker");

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
        concat!(
            "cat >/dev/null; printf '%s\\n%s\\n' ",
            "'{\"version\":1,\"event\":\"started\"}' ",
            "'{\"version\":1,\"event\":\"failed\",\"reason\":\"dispatcher failed\"}'",
        ),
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
        concat!(
            "cat >/dev/null; printf '%s\\n%s\\n' ",
            "'{\"version\":1,\"event\":\"started\"}' ",
            "'{\"version\":1,\"event\":\"dispatched\"}'",
        ),
    ]);

    let outcome = supervise_command(
        &mut command,
        br#"{"version":1,"space":8,"windows":[1,2]}"#,
        Duration::from_secs(1),
    );

    assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
}

#[test]
fn dispatched_worker_returns_before_linger_completes() {
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        concat!(
            "cat >/dev/null; printf '%s\\n%s\\n' ",
            "'{\"version\":1,\"event\":\"started\"}' ",
            "'{\"version\":1,\"event\":\"dispatched\"}'; ",
            "sleep 2",
        ),
    ]);
    let started = Instant::now();

    let outcome = supervise_command(
        &mut command,
        br#"{"version":1,"space":8,"windows":[1,2]}"#,
        Duration::from_secs(3),
    );

    assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "supervisor blocked on worker linger for {:?}",
        started.elapsed()
    );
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
        concat!(
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; ",
            "sleep 5; printf '%s\\n' '{\"version\":1,\"event\":\"dispatched\"}'",
        ),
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
        concat!(
            "cat >/dev/null; printf '%s\\n' '{\"version\":1,\"event\":\"started\"}'; ",
            "dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\000' a",
        ),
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
    let request = slat_window_space_worker_protocol::WorkerRequest::new(8, vec![41, 7, 99])
        .expect("valid batch")
        .encode()
        .expect("encode request");
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        "cat > \"$1\"; printf '%s\\n' '{\"version\":1,\"event\":\"unsupported\"}'",
        "slat-worker-test",
        request_path.to_str().unwrap(),
    ]);

    let outcome = supervise_command(&mut command, &request, Duration::from_secs(1));

    assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
    let captured =
        slat_window_space_worker_protocol::WorkerRequest::decode(&fs::read(&request_path).unwrap())
            .unwrap();
    assert_eq!(captured.version, 1);
    assert_eq!(captured.space, 8);
    assert_eq!(captured.windows, vec![41, 7, 99]);
    let _ = fs::remove_file(request_path);
}

fn temp_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "slat-window-worker-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
