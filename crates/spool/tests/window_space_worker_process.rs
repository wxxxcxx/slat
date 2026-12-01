#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn hidden_worker_entrypoint_runs_before_cli_startup() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_spool"))
        .arg("__spool-window-space-worker-v1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"not-json\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(1));
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["version"], 1);
    assert_eq!(reply["event"], "failed");
    assert!(reply["reason"].as_str().is_some());
}
