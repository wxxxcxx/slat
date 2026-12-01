use crate::rpc_helpers::{request, requests_help, socket_path};
use spool_ipc::{RPCMethod, RpcClient};
use std::time::Duration;

const LAYOUT_USAGE: &str = "Usage:
  spool layout swap <dir>              Swap focused window with its directional chain neighbour:
                                       left | right | up | down (aliases h | l | k | j)
  spool layout insert <window-id> <slot> Move an existing Window Chain entry to an exact slot
  spool layout profile set <slot> <ratio> Set one current-Space slot ratio where 0 < ratio < 1
  spool layout reset                   Reset the current Space Slot Profile
  spool layout undoReset               Undo the latest current-Space reset if still available";

pub(crate) fn parse_profile_ratio(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|ratio| spool_domain::SlotProfile::is_valid_ratio(*ratio))
}

pub(crate) fn layout(args: &[String]) -> i32 {
    if requests_help(args) {
        println!("{LAYOUT_USAGE}");
        return 0;
    }

    let Some(operation) = args.first().map(String::as_str) else {
        println!("{LAYOUT_USAGE}");
        return 1;
    };
    let mut request = request(RPCMethod::Layout);
    match operation {
        "swap" if args.len() == 2 => {
            let Some(direction) = spool_domain::FocusCommand::parse(&args[1])
                .and_then(spool_domain::FocusCommand::direction)
            else {
                println!("{LAYOUT_USAGE}");
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), direction.as_str().into()),
            ]));
        }
        "insert" if args.len() == 3 => {
            let Ok(window_id) = args[1].parse::<u32>() else {
                println!(
                    "Invalid window ID '{}'; expected an unsigned integer",
                    args[1]
                );
                return 1;
            };
            let Ok(slot) = args[2].parse::<usize>() else {
                println!("Invalid slot '{}'; expected an unsigned integer", args[2]);
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), window_id.to_string()),
                ("slot".into(), slot.to_string()),
            ]));
        }
        "profile" if args.len() == 4 && args[1] == "set" => {
            let Ok(slot) = args[2].parse::<usize>() else {
                println!("Invalid slot '{}'; expected an unsigned integer", args[2]);
                return 1;
            };
            let Some(ratio) = parse_profile_ratio(&args[3]) else {
                println!(
                    "Invalid ratio '{}'; expected a finite number with 0 < ratio < 1",
                    args[3]
                );
                return 1;
            };
            request.params = Some(std::collections::HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), slot.to_string()),
                ("ratio".into(), ratio.to_string()),
            ]));
        }
        "reset" if args.len() == 1 => {
            request.params = Some(std::collections::HashMap::from([(
                "operation".into(),
                "reset".into(),
            )]));
        }
        "undoReset" if args.len() == 1 => {
            request.params = Some(std::collections::HashMap::from([(
                "operation".into(),
                "undoReset".into(),
            )]));
        }
        _ => {
            println!("{LAYOUT_USAGE}");
            return 1;
        }
    }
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
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
        return 1;
    }

    let data = response.data.unwrap_or_default();
    let status = data
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let outcome = data
        .get("outcome")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match (operation, status, outcome) {
        ("swap", "swapped", _) => {
            let container_a = data
                .get("containerA")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            let container_b = data
                .get("containerB")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            println!("✅ Swapped chain windows {container_a} and {container_b}.");
            0
        }
        ("swap", _, "noNeighbour") => {
            println!("↔️  Layout swap: no window in that direction.");
            0
        }
        ("insert", "inserted", _) => {
            let slot = data
                .get("slot")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            println!("✅ Inserted window #{} at slot {slot}.", args[1]);
            0
        }
        ("profile", "applied", _) => {
            println!("✅ Set slot {} ratio to {}.", args[2], args[3]);
            0
        }
        ("reset", "applied", _) => {
            println!("✅ Reset the current Space Slot Profile.");
            0
        }
        ("undoReset", "applied", _) => {
            println!("✅ Restored the Slot Profile saved before reset.");
            0
        }
        (_, _, outcome) if !outcome.is_empty() => {
            println!("❌ Layout {operation}: {outcome}");
            1
        }
        _ => {
            println!("❌ Layout {operation}: missing or invalid response status");
            1
        }
    }
}
