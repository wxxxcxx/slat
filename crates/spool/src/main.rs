#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// Daemon entry point: startup failures have no other channel than stderr.
#![allow(clippy::print_stderr)]
//! Thin Spool binary entry point.

use spool_daemon::{LifecycleConfig, run as run_daemon};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some(code) = spool_platform::run_window_space_worker_if_requested() {
        return ExitCode::from(code);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str).unwrap_or("run") {
        "run" => match run_daemon(daemon_config()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("spool: {error}");
                ExitCode::FAILURE
            }
        },
        _ => ExitCode::from(spool_cli::run(&args) as u8),
    }
}

fn daemon_config() -> LifecycleConfig {
    LifecycleConfig::new(
        env_path("SPOOL_SOCKET_PATH", "/tmp/spool.sock"),
        env_path("SPOOL_DAEMON_LOG", "/tmp/spool-daemon.log"),
        env!("CARGO_PKG_VERSION"),
    )
}

fn env_path(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fallback))
}
