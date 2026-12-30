use crate::cli::StatusArgs;
use crate::rpc_helpers::{request, socket_path};
use crate::status::{self, DaemonStatus, collect_local, daemon_from_response, render_status};
use slat_ipc::{RPCMethod, RpcClient};
use slat_platform_macos::SystemDesktop;
use std::time::Duration;

pub(crate) fn status(StatusArgs { windows, json }: StatusArgs) -> i32 {
    let socket = socket_path();
    let client = RpcClient::new(&socket);

    // `--windows` text output is the layout snapshot alone: it is the removed
    // standalone command's output, and it must stay a read-only view of cached
    // facts, so it never asks the daemon for the status payload or reads AX.
    if windows && !json {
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

    let windows = if windows {
        match fetch_dump_snapshot(&client) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                if json {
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

    if json {
        return match status::render_status_json(daemon_payload, &daemon, windows.as_ref()) {
            Ok(payload) => match serde_json::to_string_pretty(&payload) {
                Ok(rendered) => {
                    println!("{rendered}");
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

/// `status` is a native command, so its offline wording is part of its stable
/// output and does not use the `action`/`daemon` shared diagnostic.
fn fetch_dump_snapshot(client: &RpcClient) -> Result<slat_ipc::DumpSnapshot, String> {
    const UNREACHABLE: &str =
        "Could not connect to Slat daemon via Local IPC socket. Is 'slat run' running?";
    let response = client
        .call(request(RPCMethod::Dump), Duration::from_secs(3))
        .map_err(|_| UNREACHABLE.to_string())?;
    if !response.success {
        return Err(format!(
            "Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        ));
    }
    serde_json::from_value::<slat_ipc::DumpSnapshot>(response.data.unwrap_or_default())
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
