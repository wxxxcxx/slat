use crate::rpc_helpers::{request, socket_path, swift_style_io_error};
use spool_domain::{RescueOutcome, RescueSummary};
use spool_ipc::{RPCMethod, RPCRequest, RpcClient};
use std::time::Duration;

pub(super) fn toggle() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Toggle), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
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
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

pub(super) fn reconcile() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Reconcile), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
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

pub(super) fn rescue() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Rescue), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 0;
    }
    let data = response.data.unwrap_or_default();
    let Some(scanned) = data.get("scanned").and_then(serde_json::Value::as_u64) else {
        println!(concat!(
            "❌ Failed: rescue returned no outcome counts ",
            "(is the daemon or the CLI out of date? the rescue payload keys changed)",
        ));
        return 1;
    };
    let Some(offscreen) = data.get("offscreen").and_then(serde_json::Value::as_u64) else {
        println!(concat!(
            "❌ Failed: rescue returned no outcome counts ",
            "(is the daemon or the CLI out of date? the rescue payload keys changed)",
        ));
        return 1;
    };
    let Some(moved) = data.get("moved").and_then(serde_json::Value::as_u64) else {
        println!(concat!(
            "❌ Failed: rescue returned no outcome counts ",
            "(is the daemon or the CLI out of date? the rescue payload keys changed)",
        ));
        return 1;
    };
    let Some(unreadable) = data.get("unreadable").and_then(serde_json::Value::as_u64) else {
        println!(concat!(
            "❌ Failed: rescue returned no outcome counts ",
            "(is the daemon or the CLI out of date? the rescue payload keys changed)",
        ));
        return 1;
    };
    let summary = RescueSummary::describe(RescueOutcome::new(
        scanned as usize,
        scanned.saturating_sub(unreadable) as usize,
        offscreen as usize,
        moved as usize,
    ));
    println!("{}", summary.message);
    if summary.is_failure { 1 } else { 0 }
}

pub(super) fn rpc(args: &[String]) -> i32 {
    let Some(method) = args.first() else {
        println!("Usage: spool rpc <method> [key:value ...]");
        return 1;
    };

    let mut params = std::collections::HashMap::new();
    for parameter in &args[1..] {
        if let Some((key, value)) = parameter.split_once(':') {
            params.insert(key.to_owned(), value.to_owned());
        }
    }

    let mut request = RPCRequest {
        id: format!("cli-{}", std::process::id()),
        method: method.clone(),
        params: None,
    };
    request.params = (!params.is_empty()).then_some(params);
    match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
        Ok(response) => match serde_json::to_string(&response) {
            Ok(json) => println!("{json}"),
            Err(error) => println!("❌ RPC call failed: {error}"),
        },
        Err(error) => println!("❌ RPC call failed: {}", swift_style_io_error(&error)),
    }
    0
}

pub(super) fn quit() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::Quit), Duration::from_secs(30)) {
        Ok(response) => response,
        Err(_) => {
            println!("❌ Spool daemon is not running.");
            return 0;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 0;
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

/// What `spool quit` prints for one shutdown result. The `unrestored` count
/// also includes a restore pass whose window inventory was unreadable, so a
/// failed enumeration shows up here instead of only in the daemon log.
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
