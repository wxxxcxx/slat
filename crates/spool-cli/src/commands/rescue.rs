//! `spool rescue [--standalone]`: dual-mode orphan rescue.
//!
//! Default mode asks the daemon over Local IPC with a 30s timeout. Only when
//! no daemon is listening (socket path missing or a stale socket with nothing
//! bound) does the CLI fall back to a local standalone rescue across all
//! Spaces; a timeout, a protocol error, or a permission-denied connect error
//! is reported instead, so a hung daemon never causes two writers at once.

use crate::rpc_helpers::{request, socket_path};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, RESTORE_ATTEMPTS, RESTORE_SETTLE,
    ReadError, RescueOutcome, RescueSummary, RestoreService,
};
use spool_ipc::{RPCMethod, RPCResponse, RpcCallError, RpcClient};
use spool_platform::{SystemDesktop, SystemWindowWriter};
use std::time::Duration;

pub(crate) const RESCUE_RPC_TIMEOUT: Duration = Duration::from_secs(30);

const USAGE: &str = "Usage: spool rescue [--standalone]";
const UNREACHABLE_HINT: &str = "spool rescue --standalone";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RescueCommand {
    Help,
    Run { standalone: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RescueOutput {
    pub(crate) lines: Vec<String>,
    pub(crate) exit_code: i32,
}

impl RescueOutput {
    fn success(line: String) -> Self {
        Self {
            lines: vec![line],
            exit_code: 0,
        }
    }

    fn failure(lines: Vec<String>) -> Self {
        Self {
            lines,
            exit_code: 1,
        }
    }
}

pub(crate) fn parse_rescue_options(args: &[String]) -> Result<RescueCommand, String> {
    let mut standalone = false;
    let mut help = false;
    for arg in args {
        match arg.as_str() {
            "--standalone" if standalone => {
                return Err(format!(
                    "Duplicate option for rescue: '--standalone'\n\n{USAGE}"
                ));
            }
            "--standalone" => standalone = true,
            "--help" | "-h" => help = true,
            unknown => {
                return Err(format!("Unknown option for rescue: '{unknown}'\n\n{USAGE}"));
            }
        }
    }
    Ok(if help {
        RescueCommand::Help
    } else {
        RescueCommand::Run { standalone }
    })
}

/// Pure orchestration of both modes; the transport and the desktop are
/// injected so every branch is unit-testable without a daemon.
pub(crate) fn execute_rescue(
    args: &[String],
    call_daemon: impl FnOnce() -> Result<RPCResponse, RpcCallError>,
    run_standalone: impl FnOnce() -> Result<RescueOutcome, ReadError>,
) -> RescueOutput {
    let command = match parse_rescue_options(args) {
        Ok(command) => command,
        Err(message) => return RescueOutput::failure(vec![format!("❌ {message}")]),
    };
    match command {
        RescueCommand::Help => RescueOutput::success(HELP.to_owned()),
        RescueCommand::Run { standalone: true } => standalone_output(run_standalone),
        RescueCommand::Run { standalone: false } => match call_daemon() {
            Ok(response) => daemon_response_output(response),
            Err(error) if error.is_daemon_unreachable() => {
                let notice =
                    "ℹ️ Spool daemon is not running; running standalone rescue across all Spaces.";
                let mut output = standalone_output(run_standalone);
                output.lines.insert(0, notice.to_owned());
                output
            }
            Err(error) => RescueOutput::failure(vec![
                format!("❌ {error}"),
                format!("Run `{UNREACHABLE_HINT}` to rescue without the daemon."),
            ]),
        },
    }
}

fn standalone_output(
    run_standalone: impl FnOnce() -> Result<RescueOutcome, ReadError>,
) -> RescueOutput {
    match run_standalone() {
        Ok(outcome) => {
            let summary = RescueSummary::describe(outcome);
            let mut output = RescueOutput::success(format!("[standalone] {}", summary.message));
            output.exit_code = i32::from(summary.is_failure);
            output
        }
        Err(error) => RescueOutput::failure(vec![format!("❌ [standalone] {error}")]),
    }
}

fn daemon_response_output(response: RPCResponse) -> RescueOutput {
    if !response.success {
        let error = response.error.unwrap_or_else(|| "Unknown error".into());
        return RescueOutput::failure(vec![format!("❌ Failed: {error}")]);
    }
    let data = response.data.unwrap_or_default();
    let count = |key: &str| data.get(key).and_then(serde_json::Value::as_u64);
    let (Some(scanned), Some(offscreen), Some(moved), Some(unreadable)) = (
        count("scanned"),
        count("offscreen"),
        count("moved"),
        count("unreadable"),
    ) else {
        return RescueOutput::failure(vec![
            concat!(
                "❌ Failed: rescue returned no outcome counts ",
                "(is the daemon or the CLI out of date? the rescue payload keys changed)",
            )
            .to_owned(),
        ]);
    };
    let summary = RescueSummary::describe(RescueOutcome::new(
        scanned as usize,
        scanned.saturating_sub(unreadable) as usize,
        offscreen as usize,
        moved as usize,
    ));
    let mut output = RescueOutput::success(summary.message);
    output.exit_code = i32::from(summary.is_failure);
    output
}

/// Debug-only E2E seam: the deterministic suite sets it so the CLI never
/// touches the real desktop. Release builds always answer `false`.
fn e2e_empty_desktop() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_E2E_EMPTY_DESKTOP").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

struct NoopDiagnostics;

impl DiagnosticsReporting for NoopDiagnostics {
    fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
        false
    }

    fn report(&self, _event: DiagnosticEvent) {}
}

fn run_local_standalone_rescue() -> Result<RescueOutcome, ReadError> {
    // Debug-only E2E seam: fakes an empty desktop so the deterministic suite
    // never touches the real one. Release builds never take this branch.
    if e2e_empty_desktop() {
        return Ok(RescueOutcome::new(0, 0, 0, 0));
    }
    let desktop = SystemDesktop::new();
    let writer = SystemWindowWriter::new();
    let diagnostics = NoopDiagnostics;
    RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
        .with_policy(RESTORE_ATTEMPTS, RESTORE_SETTLE)
        .standalone_rescue()
}

pub(crate) fn rescue(args: &[String]) -> i32 {
    let output = execute_rescue(
        args,
        || {
            RpcClient::new(socket_path())
                .call_classified(request(RPCMethod::Rescue), RESCUE_RPC_TIMEOUT)
        },
        run_local_standalone_rescue,
    );
    for line in &output.lines {
        println!("{line}");
    }
    output.exit_code
}

const HELP: &str = "Usage: spool rescue [--standalone]

Recall every offscreen standard window back to its display.
  (default)     Ask the running daemon. If no daemon is listening, rescue
                locally across all Spaces instead (marked [standalone]).
  --standalone  Rescue locally without asking the daemon, even when a daemon
                is running or hung.
Frame writes do not change Space membership: a window a rule moved to
another Space is returned by `rules undo <window-id>`, not by rescue.";
