use crate::cli::{
    DisplayCommand, DisplayTargetArgs, DisplayTargetFollowArgs, FocusArgs, SpaceCommand,
    SpaceDestroyArgs, SpaceReorderArgs, SpaceTargetArgs, SpaceTargetFollowArgs, SwapArgs,
};
use crate::rpc_helpers::{call_daemon, call_outcome, failed_line, request};
use slat_ipc::RPCMethod;
use slat_platform_api::legacy::ContainerId;
use std::collections::HashMap;
use std::time::Duration;

const SWAP_USAGE: &str = concat!(
    "Usage:\n  slat action swap <dir>         Swap the focused tiling container with its ",
    "nearest\n                                  neighbour in that direction: left | right | up ",
    "| down\n                                  (aliases h | l | k | j)\n  slat action swap ",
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
    let valid_direction = slat_platform_api::legacy::FocusCommand::parse(&word)
        .and_then(slat_platform_api::legacy::FocusCommand::direction)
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
    "Usage:\n  slat action space switch <next|prev|space-id>\n  ",
    "slat action space move <next|prev|space-id> [--follow|--no-follow]\n  ",
    "slat action space create\n  ",
    "slat action space destroy [current|space-id|index:<n>]\n  ",
    "slat action space reorder <prev|next|index>",
);

pub(crate) fn space(command: SpaceCommand) -> i32 {
    match command {
        SpaceCommand::Create => {
            call_space_lifecycle(RPCMethod::CreateSpace, HashMap::new(), "create", "")
        }
        SpaceCommand::Destroy(SpaceDestroyArgs { target }) => {
            let target = target.unwrap_or_else(|| "current".into());
            let params = match destroy_params(&target) {
                Some(params) => params,
                None => {
                    eprintln!("{SPACE_USAGE}");
                    return 1;
                }
            };
            call_space_lifecycle(RPCMethod::DestroySpace, params, "destroy", &target)
        }
        SpaceCommand::Reorder(SpaceReorderArgs { target }) => {
            let params = match reorder_params(&target) {
                Some(params) => params,
                None => {
                    eprintln!("{SPACE_USAGE}");
                    return 1;
                }
            };
            call_space_lifecycle(RPCMethod::MoveSpace, params, "reorder", &target)
        }
        SpaceCommand::Switch(SpaceTargetArgs { target }) => {
            switch_or_move(RPCMethod::SwitchSpace, target, None)
        }
        SpaceCommand::Move(SpaceTargetFollowArgs {
            target,
            follow: _,
            no_follow,
        }) => switch_or_move(RPCMethod::MoveContainerToSpace, target, Some(!no_follow)),
    }
}

fn switch_or_move(method: RPCMethod, target: String, follow: Option<bool>) -> i32 {
    let mut params = HashMap::new();
    if matches!(target.as_str(), "next" | "prev") {
        params.insert("direction".into(), target.clone());
    } else if target.parse::<u64>().is_ok() {
        params.insert("spaceId".into(), target.clone());
    } else {
        eprintln!("{SPACE_USAGE}");
        return 1;
    }
    if let Some(follow) = follow {
        params.insert(
            "follow".into(),
            if follow { "true" } else { "false" }.into(),
        );
    }
    call_outcome(method, params, "space", &target)
}

fn destroy_params(target: &str) -> Option<HashMap<String, String>> {
    if target == "current" {
        return Some(HashMap::new());
    }
    if let Some(index) = target.strip_prefix("index:") {
        return index
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(|index| HashMap::from([("index".into(), index.to_string())]));
    }
    target
        .parse::<u64>()
        .ok()
        .map(|_| HashMap::from([("spaceId".into(), target.to_string())]))
}

fn reorder_params(target: &str) -> Option<HashMap<String, String>> {
    match target {
        "prev" | "next" => Some(HashMap::from([("direction".into(), target.to_string())])),
        _ => target
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(|index| HashMap::from([("index".into(), index.to_string())])),
    }
}

fn call_space_lifecycle(
    method: RPCMethod,
    params: HashMap<String, String>,
    kind: &str,
    target: &str,
) -> i32 {
    let mut request = request(method);
    request.params = Some(params);
    let Ok(response) = call_daemon(request, Duration::from_secs(30)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
    let data = response.data.unwrap_or_default();
    let outcome = data
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("failed");
    let label = if target.is_empty() {
        format!("space {kind}")
    } else {
        format!("space {kind} {target}")
    };
    match outcome {
        "created" | "destroyed" | "moved" => {
            let detail = data
                .get("spaceId")
                .and_then(serde_json::Value::as_u64)
                .map(|id| format!(" (spaceId={id})"))
                .unwrap_or_default();
            println!("✅ {label}: {outcome}{detail}");
            0
        }
        "noChange" => {
            println!("↔️  {label}: no change");
            0
        }
        other => {
            println!("❌ {label}: {other}");
            1
        }
    }
}

const DISPLAY_USAGE: &str = concat!(
    "Usage:\n  slat action display focus <left|right|up|down|display-id>\n  ",
    "slat action display move <left|right|up|down|display-id> [--follow]  # tiling only",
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

#[cfg(test)]
mod tests {
    use super::{destroy_params, reorder_params};
    use std::collections::HashMap;

    #[test]
    fn space_lifecycle_cli_targets_map_to_rpc_parameters() {
        assert_eq!(destroy_params("current"), Some(HashMap::new()));
        assert_eq!(
            destroy_params("368"),
            Some(HashMap::from([("spaceId".into(), "368".into())]))
        );
        assert_eq!(
            destroy_params("index:2"),
            Some(HashMap::from([("index".into(), "2".into())]))
        );
        assert_eq!(destroy_params("index:0"), None);
        assert_eq!(destroy_params("not-a-space"), None);

        assert_eq!(
            reorder_params("prev"),
            Some(HashMap::from([("direction".into(), "prev".into())]))
        );
        assert_eq!(
            reorder_params("next"),
            Some(HashMap::from([("direction".into(), "next".into())]))
        );
        assert_eq!(
            reorder_params("3"),
            Some(HashMap::from([("index".into(), "3".into())]))
        );
        assert_eq!(reorder_params("0"), None);
        assert_eq!(reorder_params("sideways"), None);
    }
}
