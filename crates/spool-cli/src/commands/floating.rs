use crate::cli::FloatingMoveArgs;
use crate::rpc_helpers::{daemon_unreachable, request, socket_path};
use spool_ipc::{RPCMethod, RpcClient};
use std::collections::HashMap;
use std::time::Duration;

const FLOATING_MOVE_INVALID: &str = concat!(
    "Invalid floating move: --dx and --dy must each be provided once as ",
    "finite numbers.",
);

pub(super) fn move_floating(direction: String) -> i32 {
    geometry_command(direction, RPCMethod::MoveWindow, "Move", "↔️")
}

pub(super) fn resize_floating(direction: String) -> i32 {
    geometry_command(direction, RPCMethod::ResizeWindow, "Resize", "⤢")
}

pub(crate) fn floating(move_args: FloatingMoveArgs) -> i32 {
    let (dx, dy) = (move_args.dx, move_args.dy);
    if !dx.is_finite() || !dy.is_finite() {
        println!("{FLOATING_MOVE_INVALID}");
        return 1;
    }
    // Invariant: both components were validated as finite above.
    #[allow(clippy::expect_used)]
    let command = spool_ipc::FloatingMove::new(dx, dy)
        .expect("finite CLI arguments produce a valid FloatingMove");
    let socket = socket_path();
    let mut request = request(RPCMethod::FloatingMove);
    request.params = Some(HashMap::from([
        ("dx".into(), command.dx.to_string()),
        ("dy".into(), command.dy.to_string()),
    ]));
    let response = match RpcClient::new(&socket).call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
            return 1;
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
        0
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        1
    }
}

fn geometry_command(direction: String, method: RPCMethod, label: &str, icon: &str) -> i32 {
    let socket = socket_path();
    let mut request = request(method);
    request.params = Some(HashMap::from([("direction".into(), direction.clone())]));
    let client = RpcClient::new(&socket);
    let response = match client.call(request, Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
            return 1;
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
        0
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        1
    }
}

pub(super) fn toggle_floating() -> i32 {
    let socket = socket_path();
    let client = RpcClient::new(&socket);
    let response = match client.call(request(RPCMethod::ToggleFloating), Duration::from_secs(3)) {
        Ok(response) => response,
        Err(_) => {
            println!("{}", daemon_unreachable(&socket));
            return 1;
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
        0
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        1
    }
}
