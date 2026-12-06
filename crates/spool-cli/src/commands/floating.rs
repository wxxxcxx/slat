use crate::cli::FloatingMoveArgs;
use crate::rpc_helpers::{call_daemon, failed_line, request};
use spool_ipc::RPCMethod;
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
    let mut request = request(RPCMethod::FloatingMove);
    request.params = Some(HashMap::from([
        ("dx".into(), command.dx.to_string()),
        ("dy".into(), command.dy.to_string()),
    ]));
    let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
    let outcome = response
        .data
        .as_ref()
        .and_then(|data| data.get("outcome"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    println!("↔️  Floating move: {outcome}");
    0
}

fn geometry_command(direction: String, method: RPCMethod, label: &str, icon: &str) -> i32 {
    let mut request = request(method);
    request.params = Some(HashMap::from([("direction".into(), direction.clone())]));
    let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
    let outcome = response
        .data
        .as_ref()
        .and_then(|data| data.get("outcome"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    println!("{icon}  {label} {direction}: {outcome}");
    0
}

pub(super) fn toggle_floating() -> i32 {
    let Ok(response) = call_daemon(request(RPCMethod::ToggleFloating), Duration::from_secs(3))
    else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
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
}
