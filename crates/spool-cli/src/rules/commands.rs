use super::render::{render_explain, render_rules, render_undo};
use spool_config::{discover_user, load_startup_document, report_discovery};
use spool_ipc::{RPCMethod, RpcClient, RuleExplainReport, RuleUndoReport};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const RULES_USAGE: &str = "Usage:
  spool rules list                  Print the window rules in effect, in matching order
                                    (reads the config file; no daemon needed)
  spool rules explain <window-id>   Show one window's live facts, matched rule,
                                    application state and last error
  spool rules undo <window-id>      Move a window a rule sent to another Space back to
                                    its visible Space and clear its rule state

`spool rescue` only recalls off-screen windows within their own Space; it does not return a
window a rule moved to another Space. Use `rules undo` for that.";

const DAEMON_UNAVAILABLE: &str =
    "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?";

pub(crate) fn run(args: &[String]) -> i32 {
    run_with_socket(args, crate::socket_path())
}

pub(super) fn run_with_socket(args: &[String], socket: PathBuf) -> i32 {
    match args {
        [] => list(),
        [command] if command == "list" => list(),
        [command] if is_help(command) => {
            println!("{RULES_USAGE}");
            0
        }
        [command, window] if command == "explain" => explain(window, &socket),
        [command, window] if command == "undo" => undo(window, &socket),
        _ => {
            println!("{RULES_USAGE}");
            1
        }
    }
}

fn is_help(argument: &str) -> bool {
    matches!(argument, "--help" | "-h" | "help")
}

fn list() -> i32 {
    let discovery = discover_user();
    let path = discovery.selected_path().to_path_buf();
    report_discovery(&discovery);
    // Same startup document the daemon reads, including the all-or-nothing
    // fallback to the bundled defaults on a config error.
    let document = load_startup_document(&path);
    println!(
        "config: {} ({})",
        path.display(),
        discovery.selected_format().as_str()
    );
    print!("{}", render_rules(&document.rule_set));
    0
}

fn parse_window_id(raw: &str) -> Option<u32> {
    raw.strip_prefix('#').unwrap_or(raw).parse::<u32>().ok()
}

fn explain(raw_window: &str, socket: &Path) -> i32 {
    let Some(window_id) = parse_window_id(raw_window) else {
        println!(
            "❌ Invalid window id '{raw_window}'; expected a numeric window id (for example 1234)."
        );
        return 1;
    };
    let mut request = crate::request(RPCMethod::RulesExplain);
    request.params = Some(HashMap::from([(
        "windowId".to_owned(),
        window_id.to_string(),
    )]));
    let response = match RpcClient::new(socket).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{DAEMON_UNAVAILABLE}");
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let report: RuleExplainReport = match serde_json::from_value(response.data.unwrap_or_default())
    {
        Ok(report) => report,
        Err(error) => {
            println!("❌ Failed: the daemon returned an unreadable rule explanation ({error})");
            return 1;
        }
    };
    println!("{}", render_explain(&report));
    // Only a readable, existing window is a successful explanation. Not-found
    // and unreadable facts are "did not do it", not success.
    if report.exists == Some(true) { 0 } else { 1 }
}

fn undo(raw_window: &str, socket: &Path) -> i32 {
    let Some(window_id) = parse_window_id(raw_window) else {
        println!(
            "❌ Invalid window id '{raw_window}'; expected a numeric window id (for example 1234)."
        );
        return 1;
    };
    let mut request = crate::request(RPCMethod::RulesUndo);
    request.params = Some(HashMap::from([(
        "windowId".to_owned(),
        window_id.to_string(),
    )]));
    let response = match RpcClient::new(socket).call(request, Duration::from_secs(30)) {
        Ok(response) => response,
        Err(_) => {
            println!("{DAEMON_UNAVAILABLE}");
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let report: RuleUndoReport = match serde_json::from_value(response.data.unwrap_or_default()) {
        Ok(report) => report,
        Err(error) => {
            println!("❌ Failed: the daemon returned an unreadable rule undo report ({error})");
            return 1;
        }
    };
    println!("{}", render_undo(&report));
    if matches!(report.outcome.as_str(), "moved" | "alreadyVisible") {
        0
    } else {
        1
    }
}
