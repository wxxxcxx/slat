use crate::cli::{
    DisplayCommand, DisplayTargetArgs, DisplayTargetFollowArgs, FocusArgs, SpaceCommand,
    SpaceTargetArgs, SpaceTargetFollowArgs, SwapArgs,
};
use crate::rpc_helpers::{call_daemon, call_outcome, failed_line, request};
use spool_domain::ContainerId;
use spool_ipc::RPCMethod;
use std::collections::HashMap;
use std::time::Duration;

const SWAP_USAGE: &str = concat!(
    "Usage:\n  spool action swap <dir>         Swap the focused tiling container with its ",
    "nearest\n                                  neighbour in that direction: left | right | up ",
    "| down\n                                  (aliases h | l | k | j)\n  spool action swap ",
    "<id1> <id2>     Swap two explicit tiling ContainerIDs (t:<node>)",
);

pub(super) fn swap(args: SwapArgs) -> i32 {
    if let Some(second) = args.second {
        if args.first.parse::<ContainerId>().is_err() || second.parse::<ContainerId>().is_err() {
            eprintln!("{SWAP_USAGE}");
            return 1;
        }
        let mut request = request(RPCMethod::Swap);
        request.params = Some(HashMap::from([
            ("containerA".into(), args.first.clone()),
            ("containerB".into(), second.clone()),
        ]));
        let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
            return 1;
        };
        if !response.success {
            failed_line(&response);
            return 1;
        }
        let data = response.data.unwrap_or_default();
        if data.get("status").and_then(serde_json::Value::as_str) == Some("swapped") {
            println!("✅ Swapped containers {} and {}.", args.first, second);
            return 0;
        }
        let outcome = data
            .get("outcome")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("failed");
        println!("❌ Swap {} and {}: {outcome}", args.first, second);
        return 1;
    }

    let word = args.first.clone();
    let valid_direction = spool_domain::FocusCommand::parse(&word)
        .and_then(spool_domain::FocusCommand::direction)
        .is_some();
    if !valid_direction {
        eprintln!("{SWAP_USAGE}");
        return 1;
    }
    let mut request = request(RPCMethod::Swap);
    request.params = Some(HashMap::from([("direction".into(), word.clone())]));
    let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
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

pub(super) fn focus(FocusArgs { direction }: FocusArgs) -> i32 {
    let mut request = request(RPCMethod::Focus);
    request.params = Some(HashMap::from([("direction".into(), direction.clone())]));
    let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
    let focused = response
        .data
        .as_ref()
        .and_then(|data| data.get("focusedWindow"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("none");
    println!("✅ Focus shifted {direction}. Current focused window: #{focused}");
    0
}

const SPACE_USAGE: &str = concat!(
    "Usage:\n  spool action space switch <next|prev|space-id>\n  ",
    "spool action space move <next|prev|space-id> [--follow]",
);

pub(crate) fn space(command: SpaceCommand) -> i32 {
    let (method, target, follow) = match command {
        SpaceCommand::Switch(SpaceTargetArgs { target }) => (RPCMethod::SwitchSpace, target, false),
        SpaceCommand::Move(SpaceTargetFollowArgs { target, follow }) => {
            (RPCMethod::MoveContainerToSpace, target, follow)
        }
    };
    let mut params = HashMap::new();
    if matches!(target.as_str(), "next" | "prev") {
        params.insert("direction".into(), target.clone());
    } else if target.parse::<u64>().is_ok() {
        params.insert("spaceId".into(), target.clone());
    } else {
        eprintln!("{SPACE_USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    call_outcome(method, params, "space", &target)
}

const DISPLAY_USAGE: &str = concat!(
    "Usage:\n  spool action display focus <left|right|up|down|display-id>\n  ",
    "spool action display move <left|right|up|down|display-id> [--follow]  # tiling only",
);

pub(crate) fn display(command: DisplayCommand) -> i32 {
    let (method, target, follow) = match command {
        DisplayCommand::Focus(DisplayTargetArgs { target }) => {
            (RPCMethod::FocusDisplay, target, false)
        }
        DisplayCommand::Move(DisplayTargetFollowArgs { target, follow }) => {
            (RPCMethod::MoveContainerToDisplay, target, follow)
        }
    };
    let mut params = HashMap::new();
    if matches!(target.as_str(), "left" | "right" | "up" | "down") {
        params.insert("direction".into(), target.clone());
    } else if !target.is_empty() {
        params.insert("displayId".into(), target.clone());
    } else {
        eprintln!("{DISPLAY_USAGE}");
        return 1;
    }
    if follow {
        params.insert("follow".into(), "true".into());
    }
    call_outcome(method, params, "display", &target)
}
