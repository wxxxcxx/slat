use crate::cli::{LayoutCommand, LayoutDirectionArgs, ProfileCommand, ProfileSetArgs};
use crate::rpc_helpers::{daemon_unreachable, request, socket_path};
use spool_ipc::{RPCMethod, RpcClient};
use std::collections::HashMap;
use std::time::Duration;

const LAYOUT_USAGE: &str = "Usage:
  spool action layout swap <dir>              Swap focused window with its directional
                                              Window Chain neighbour:
                                              left | right | up | down (aliases h | l | k | j)
  spool action layout insert <window-id> <slot> Move an existing Window Chain entry to an exact slot
  spool action layout profile set <slot> <ratio> Set one current-Space slot ratio where 0 < ratio < 1
  spool action layout reset                   Reset the current Space Slot Profile
  spool action layout undoReset               Undo the latest current-Space reset if still available";

pub(crate) fn parse_profile_ratio(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|ratio| spool_domain::SlotProfile::is_valid_ratio(*ratio))
}

pub(crate) fn layout(command: LayoutCommand) -> i32 {
    let mut request = request(RPCMethod::Layout);
    let mut echo = String::new();
    let operation = match command {
        LayoutCommand::Swap(LayoutDirectionArgs { direction }) => {
            let Some(direction) = spool_domain::FocusCommand::parse(&direction)
                .and_then(spool_domain::FocusCommand::direction)
            else {
                println!("{LAYOUT_USAGE}");
                return 1;
            };
            request.params = Some(HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), direction.as_str().into()),
            ]));
            "swap"
        }
        LayoutCommand::Insert { window_id, slot } => {
            echo = format!("✅ Inserted window #{window_id} at slot {slot}.");
            request.params = Some(HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), window_id.to_string()),
                ("slot".into(), slot.to_string()),
            ]));
            "insert"
        }
        LayoutCommand::Profile {
            command: ProfileCommand::Set(ProfileSetArgs { slot, ratio }),
        } => {
            let Some(ratio) = parse_profile_ratio(&ratio) else {
                println!("Invalid ratio '{ratio}'; expected a finite number with 0 < ratio < 1");
                return 1;
            };
            echo = format!("✅ Set slot {slot} ratio to {ratio}.");
            request.params = Some(HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), slot.to_string()),
                ("ratio".into(), ratio.to_string()),
            ]));
            "profile"
        }
        LayoutCommand::Reset => {
            request.params = Some(HashMap::from([("operation".into(), "reset".into())]));
            "reset"
        }
        LayoutCommand::UndoReset => {
            request.params = Some(HashMap::from([("operation".into(), "undoReset".into())]));
            "undoReset"
        }
    };
    let socket = socket_path();
    let client = RpcClient::new(&socket);
    let response = match client.call(request, Duration::from_secs(3)) {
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
        ("insert", "inserted", _) | ("profile", "applied", _) => {
            println!("{echo}");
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
