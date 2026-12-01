use crate::rpc_helpers::{request, requests_help, socket_path};
use spool_ipc::{RPCMethod, RpcClient};
use std::time::Duration;

pub(super) fn move_floating(args: &[String]) -> i32 {
    geometry_command(args, RPCMethod::MoveWindow, "Move", "↔️")
}

pub(super) fn resize_floating(args: &[String]) -> i32 {
    geometry_command(args, RPCMethod::ResizeWindow, "Resize", "⤢")
}

const FLOATING_MOVE_USAGE: &str = concat!(
    "Usage:\n  spool floating move --dx N --dy M    ",
    "Move the focused floating window by signed pixels",
);

pub(crate) fn floating(args: &[String]) -> i32 {
    if requests_help(args) {
        println!("{FLOATING_MOVE_USAGE}");
        return 0;
    }
    let Some((dx, dy)) = parse_floating_move_args(args) else {
        println!(
            "Invalid floating move: --dx and --dy must each be provided once as finite numbers."
        );
        println!("{FLOATING_MOVE_USAGE}");
        return 1;
    };
    // Invariant: both components were parsed as finite numbers above.
    #[allow(clippy::expect_used)]
    let command = spool_ipc::FloatingMove::new(dx, dy)
        .expect("finite CLI arguments produce a valid FloatingMove");
    let mut request = request(RPCMethod::FloatingMove);
    request.params = Some(std::collections::HashMap::from([
        ("dx".into(), command.dx.to_string()),
        ("dy".into(), command.dy.to_string()),
    ]));
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let outcome = response
            .data
            .as_ref()
            .and_then(|data| data.get("outcome"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");
        println!("↔️  Floating move: {outcome}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

pub(crate) fn parse_floating_move_args(args: &[String]) -> Option<(f64, f64)> {
    if args.first().map(String::as_str) != Some("move") {
        return None;
    }
    let mut dx = None;
    let mut dy = None;
    let mut index = 1;
    while index < args.len() {
        let slot = match args[index].as_str() {
            "--dx" if dx.is_none() => &mut dx,
            "--dy" if dy.is_none() => &mut dy,
            _ => return None,
        };
        let raw = args.get(index + 1)?;
        let value = raw.parse::<f64>().ok()?;
        if !value.is_finite() {
            return None;
        }
        *slot = Some(value);
        index += 2;
    }
    Some((dx?, dy?))
}

fn geometry_command(args: &[String], method: RPCMethod, label: &str, icon: &str) -> i32 {
    let Some(direction) = args.first() else {
        println!("Error: Missing direction. Expected: left, right, up, down");
        return 1;
    };
    let mut request = request(method);
    request.params = Some(std::collections::HashMap::from([(
        "direction".into(),
        direction.clone(),
    )]));
    let client = RpcClient::new(socket_path());
    let response = match client.call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let outcome = response
            .data
            .as_ref()
            .and_then(|data| data.get("outcome"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown");
        println!("{icon}  {label} {direction}: {outcome}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

pub(super) fn toggle_floating() -> i32 {
    let client = RpcClient::new(socket_path());
    let response = match client.call(request(RPCMethod::ToggleFloating), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 0;
        }
    };
    if response.success {
        let layer = response
            .data
            .as_ref()
            .and_then(|data| data.get("layer"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("none");
        match layer {
            "tiled" => println!("✅ Focused window is now tiled."),
            "floating" => println!("✅ Focused window is now floating."),
            "none" => println!("↔️  Toggle floating: no switchable window is focused."),
            other => println!("⚠️  Toggle floating: daemon reported an unknown layer '{other}'."),
        }
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}
