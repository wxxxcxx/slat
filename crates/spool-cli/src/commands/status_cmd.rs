use crate::rpc_helpers::{request, requests_help, socket_path};
use crate::status::{self, DaemonStatus, collect_local, daemon_from_response, render_status};
use spool_ipc::{RPCMethod, RpcClient};
use spool_platform::SystemDesktop;
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StatusOptions {
    pub(crate) json: bool,
    pub(crate) windows: bool,
}

pub(crate) fn parse_status_options(args: &[String]) -> Option<StatusOptions> {
    let mut options = StatusOptions::default();
    for arg in args {
        match arg.as_str() {
            "--json" if !options.json => options.json = true,
            "--windows" if !options.windows => options.windows = true,
            _ => return None,
        }
    }
    Some(options)
}

fn print_status_usage() {
    println!("Usage: spool status [--json] [--windows]");
    println!();
    println!("  (no flags)  Summarize the daemon, permissions, displays/Spaces, and");
    println!("              visible system windows.");
    println!("  --windows   Print the full cached display/Space/window layout (the");
    println!("              former standalone layout command); read-only, no AX refresh.");
    println!("  --json      Print a machine-readable status payload. With --windows it");
    println!("              also carries the layout snapshot under the 'windows' key.");
    println!();
    println!("Window detail separates two visibility facts:");
    println!("  onscreen=  WindowServer's on-screen fact; it is not Space-scoped, so a");
    println!("             window on another Space can still print onscreen=yes.");
    println!("  visible=   Space-scoped: yes only when the window belongs to a Visible");
    println!("             Space and is on screen; unknown when the Space facts could");
    println!("             not be read.");
}

pub(crate) fn status(args: &[String]) -> i32 {
    if requests_help(args) {
        print_status_usage();
        return 0;
    }
    let Some(options) = parse_status_options(args) else {
        print_status_usage();
        return 1;
    };

    let socket = socket_path();
    let client = RpcClient::new(&socket);

    // `--windows` text output is the layout snapshot alone: it is the removed
    // standalone command's output, and it must stay a read-only view of cached
    // facts, so it never asks the daemon for the status payload or reads AX.
    if options.windows && !options.json {
        return match fetch_dump_snapshot(&client) {
            Ok(snapshot) => {
                print!("{}", status::render_windows(&snapshot));
                0
            }
            Err(error) => {
                println!("❌ {error}");
                1
            }
        };
    }

    let daemon_live = client.is_live();
    let mut daemon_payload = None;
    let daemon = if daemon_live {
        match client.call(request(RPCMethod::Status), Duration::from_secs(3)) {
            Ok(response) => {
                if response.success {
                    daemon_payload = response.data.clone();
                }
                daemon_from_response(response)
            }
            Err(error) => DaemonStatus::Active(Err(error.to_string())),
        }
    } else {
        DaemonStatus::NotRunning
    };

    let windows = if options.windows {
        match fetch_dump_snapshot(&client) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                if options.json {
                    print_status_error_json(daemon_payload, &daemon, &error);
                } else {
                    println!("❌ {error}");
                }
                return 1;
            }
        }
    } else {
        None
    };

    if options.json {
        return match status::render_status_json(daemon_payload, &daemon, windows.as_ref()) {
            Ok(payload) => match serde_json::to_string_pretty(&payload) {
                Ok(json) => {
                    println!("{json}");
                    0
                }
                Err(error) => {
                    println!("❌ Failed to render status JSON: {error}");
                    1
                }
            },
            Err(error) => {
                println!("❌ Failed to render status JSON: {error}");
                1
            }
        };
    }

    let desktop = SystemDesktop::new();
    let local = collect_local(&desktop);
    print!(
        "{}",
        render_status(&local, &daemon, &socket.display().to_string())
    );
    0
}

/// The `dump` RPC stays for probes and real-machine regression even though the
/// CLI no longer exposes a `dump` subcommand. It reads only cached daemon
/// facts: this helper must never fall back to a live AX read or a reconcile.
fn fetch_dump_snapshot(client: &RpcClient) -> Result<spool_ipc::DumpSnapshot, String> {
    let response = client
        .call(request(RPCMethod::Dump), Duration::from_secs(3))
        .map_err(|_| {
            "Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
                .to_string()
        })?;
    if !response.success {
        return Err(format!(
            "Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        ));
    }
    serde_json::from_value::<spool_ipc::DumpSnapshot>(response.data.unwrap_or_default())
        .map_err(|error| format!("Failed to decode dump snapshot: {error}"))
}

/// A `--json` invocation must stay parseable even when the layout snapshot is
/// unreachable; the failure is reported as an `error` key next to the status
/// payload rather than as plain text.
fn print_status_error_json(
    daemon_payload: Option<serde_json::Value>,
    daemon: &DaemonStatus,
    error: &str,
) {
    let mut payload = status::render_status_json(daemon_payload, daemon, None)
        .unwrap_or_else(|_| serde_json::json!({"daemon": "unknown"}));
    payload["error"] = serde_json::Value::String(error.into());
    match serde_json::to_string_pretty(&payload) {
        Ok(json) => println!("{json}"),
        Err(_) => println!("{{\"error\":\"Failed to render status JSON\"}}"),
    }
}
