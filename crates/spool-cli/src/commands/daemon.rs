use crate::cli::RpcArgs;
use crate::rpc_helpers::{daemon_unreachable, request, socket_path, swift_style_io_error};
use spool_ipc::{RPCMethod, RPCRequest, RpcClient};
use std::collections::HashMap;
use std::time::Duration;

pub(super) fn toggle() -> i32 {
    let socket = socket_path();
    let client = RpcClient::new(&socket);
    let response = match client.call(request(RPCMethod::Toggle), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
            return 1;
        }
    };
    if response.success {
        let enabled = response
            .data
            .as_ref()
            .and_then(|data| data.get("tiling"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        println!(
            "✅ Tiling state toggled: {}",
            if enabled { "Enabled" } else { "Paused" }
        );
        0
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        1
    }
}

pub(super) fn reconcile() -> i32 {
    let socket = socket_path();
    let client = RpcClient::new(&socket);
    let response = match client.call(request(RPCMethod::Reconcile), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }
    let status = response
        .data
        .as_ref()
        .and_then(|data| data.get("status"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match status {
        "ran" => println!("✅ Reconcile ran."),
        "queued" => println!("⏳ Reconcile queued until layout gates open."),
        "disabled" => println!("⏸ Reconcile disabled: tiling is paused."),
        "retrying" => {
            println!("⏳ Reconcile could not read the facts it needed; it did not finish.")
        }
        _ => {
            println!("❌ Invalid reconcile response: missing or unknown status");
            return 1;
        }
    }
    0
}

pub(super) fn rpc(RpcArgs { method, params }: RpcArgs) -> i32 {
    let mut values = HashMap::new();
    for parameter in params {
        if let Some((key, value)) = parameter.split_once(':') {
            values.insert(key.to_owned(), value.to_owned());
        }
    }

    let mut request = RPCRequest {
        id: format!("cli-{}", std::process::id()),
        method,
        params: None,
    };
    request.params = (!values.is_empty()).then_some(values);
    let socket = socket_path();
    match RpcClient::new(&socket).call(request, Duration::from_secs(3)) {
        Ok(response) => match serde_json::to_string(&response) {
            Ok(json) => {
                println!("{json}");
                0
            }
            Err(error) => {
                println!("❌ RPC call failed: {error}");
                1
            }
        },
        Err(error) => {
            println!("{}", daemon_unreachable(&socket));
            println!("❌ RPC call failed: {}", swift_style_io_error(&error));
            1
        }
    }
}

pub(super) fn quit() -> i32 {
    let socket = socket_path();
    let client = RpcClient::new(&socket);
    let response = match client.call(request(RPCMethod::Quit), Duration::from_secs(30)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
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
    let unrestored = response
        .data
        .as_ref()
        .and_then(|data| data.get("unrestored"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    println!("{}", quit_message(unrestored));
    quit_exit_code(unrestored)
}

/// What `spool daemon quit` prints for one shutdown result. The `unrestored`
/// count also includes a restore pass whose window inventory was unreadable, so
/// a failed enumeration shows up here instead of only in the daemon log.
pub(crate) fn quit_message(unrestored: u64) -> String {
    if unrestored > 0 {
        format!(
            concat!(
                "⚠️  Spool daemon terminated, but {} window(s) could not be moved back on ",
                "screen.\n   See `log show --predicate 'subsystem == \"com.spool\"'` for which ",
                "ones and why.",
            ),
            unrestored
        )
    } else {
        "✅ Spool daemon terminated.".into()
    }
}

/// A clean quit is exit 0; an incomplete restore is exit 1 so scripts and
/// shell callers can see the failure the warning text describes.
pub(crate) fn quit_exit_code(unrestored: u64) -> i32 {
    i32::from(unrestored > 0)
}
