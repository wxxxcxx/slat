use crate::rpc_helpers::{call_outcome, request, requests_help, socket_path};
use spool_domain::ContainerId;
use spool_ipc::{RPCMethod, RpcClient};
use std::time::Duration;

const SWAP_USAGE: &str = concat!(
    "Usage:\n  spool swap <dir>              Swap the focused tiling container with its nearest ",
    "neighbour in that\n                                direction: left | right | up | down ",
    "(aliases h | l | k | j)\n  spool swap <id1> <id2>        Swap two explicit tiling ",
    "ContainerIDs (t:<node>)",
);

pub(super) fn swap(args: &[String]) -> i32 {
    if args.len() == 2 {
        if args[0].parse::<ContainerId>().is_err() || args[1].parse::<ContainerId>().is_err() {
            println!("{SWAP_USAGE}");
            return 1;
        }
        let mut request = request(RPCMethod::Swap);
        request.params = Some(std::collections::HashMap::from([
            ("containerA".into(), args[0].clone()),
            ("containerB".into(), args[1].clone()),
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
        if !response.success {
            println!(
                "❌ Failed: {}",
                response.error.unwrap_or_else(|| "Unknown error".into())
            );
            return 1;
        }
        let data = response.data.unwrap_or_default();
        if data.get("status").and_then(serde_json::Value::as_str) == Some("swapped") {
            println!("✅ Swapped containers {} and {}.", args[0], args[1]);
            return 0;
        }
        let outcome = data
            .get("outcome")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("failed");
        println!("❌ Swap {} and {}: {outcome}", args[0], args[1]);
        return 1;
    }

    let Some(word) = args.first() else {
        println!("{SWAP_USAGE}");
        return 1;
    };
    let valid_direction = spool_domain::FocusCommand::parse(word)
        .and_then(spool_domain::FocusCommand::direction)
        .is_some();
    if !valid_direction {
        println!("{SWAP_USAGE}");
        return 1;
    }
    let mut request = request(RPCMethod::Swap);
    request.params = Some(std::collections::HashMap::from([(
        "direction".into(),
        word.clone(),
    )]));
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(3)) {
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
    if data.get("status").and_then(serde_json::Value::as_str) == Some("swapped") {
        let container_a = data
            .get("containerA")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let container_b = data
            .get("containerB")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        println!("✅ Swapped containers {container_a} and {container_b} ({word}).");
        return 0;
    }
    let outcome = data
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("failed");
    if outcome == "noNeighbour" {
        println!("↔️  Swap {word}: no window in that direction.");
        0
    } else {
        println!("❌ Swap {word}: {outcome}");
        1
    }
}

pub(super) fn focus(args: &[String]) -> i32 {
    let Some(direction) = args.first() else {
        println!(
            "Error: Missing direction. Expected: left, right, up, down, first, last, next, prev"
        );
        return 1;
    };
    let mut request = request(RPCMethod::Focus);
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
        let focused = response
            .data
            .as_ref()
            .and_then(|data| data.get("focusedWindow"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("none");
        println!("✅ Focus shifted {direction}. Current focused window: #{focused}");
    } else {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
    }
    0
}

pub(crate) fn space(args: &[String]) -> i32 {
    const USAGE: &str = concat!(
        "Usage:\n  spool space switch <next|prev|space-id>\n  ",
        "spool space move <next|prev|space-id> [--follow]",
    );
    if requests_help(args) {
        println!("{USAGE}");
        return 0;
    }
    if args.len() < 2 {
        println!("{USAGE}");
        return 1;
    }
    let action = args[0].as_str();
    let target = args[1].as_str();
    let follow = args.iter().skip(2).any(|arg| arg == "--follow");
    let valid_tail = args
        .iter()
        .skip(2)
        .all(|arg| action == "move" && arg == "--follow");
    if !valid_tail || !matches!(action, "switch" | "move") {
        println!("{USAGE}");
        return 1;
    }
    let mut params = std::collections::HashMap::new();
    if matches!(target, "next" | "prev") {
        params.insert("direction".into(), target.into());
    } else if target.parse::<u64>().is_ok() {
        params.insert("spaceId".into(), target.into());
    } else {
        println!("{USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    let method = if action == "switch" {
        RPCMethod::SwitchSpace
    } else {
        RPCMethod::MoveContainerToSpace
    };
    call_outcome(method, params, "space", target)
}

pub(crate) fn display(args: &[String]) -> i32 {
    const USAGE: &str = concat!(
        "Usage:\n  spool display focus <left|right|up|down|display-id>\n  ",
        "spool display move <left|right|up|down|display-id> [--follow]  # tiling only",
    );
    if requests_help(args) {
        println!("{USAGE}");
        return 0;
    }
    if args.len() < 2 {
        println!("{USAGE}");
        return 1;
    }
    let action = args[0].as_str();
    let target = args[1].as_str();
    let follow = args.iter().skip(2).any(|arg| arg == "--follow");
    let valid_tail = args
        .iter()
        .skip(2)
        .all(|arg| action == "move" && arg == "--follow");
    if !valid_tail || !matches!(action, "focus" | "move") {
        println!("{USAGE}");
        return 1;
    }
    let mut params = std::collections::HashMap::new();
    if matches!(target, "left" | "right" | "up" | "down") {
        params.insert("direction".into(), target.into());
    } else if !target.is_empty() {
        params.insert("displayId".into(), target.into());
    } else {
        println!("{USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    let method = if action == "focus" {
        RPCMethod::FocusDisplay
    } else {
        RPCMethod::MoveContainerToDisplay
    };
    call_outcome(method, params, "display", target)
}
