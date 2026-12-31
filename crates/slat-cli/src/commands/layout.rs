use crate::cli::{LayoutCommand, LayoutDirectionArgs, ProfileCommand, ProfileSetArgs};
use crate::rpc_helpers::{call_daemon, failed_line, request};
use slat_ipc::RPCMethod;
use std::collections::HashMap;
use std::time::Duration;

const LAYOUT_USAGE: &str = "Usage:
  slat action layout swap <dir>              Swap focused window with its directional
                                              Window Chain neighbour:
                                              left | right | up | down (aliases h | l | k | j)
  slat action layout insert <window-id> <slot> Move an existing Window Chain entry to an exact slot
  slat action layout profile set <slot> <ratio> Set one current-Space slot ratio where 0 < ratio < 1
  slat action layout reset                   Reset the current Space Slot Profile
  slat action layout undoReset               Undo the latest current-Space reset if still available";

pub(crate) fn parse_profile_ratio(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|ratio| slat_platform_api::legacy::SlotProfile::is_valid_ratio(*ratio))
}

pub(crate) fn layout(command: LayoutCommand) -> i32 {
    let mut request = request(RPCMethod::Layout);
    let mut echo = String::new();
    let operation = match command {
        LayoutCommand::Swap(LayoutDirectionArgs { direction }) => {
            let Some(direction) = slat_platform_api::legacy::FocusCommand::parse(&direction)
                .and_then(slat_platform_api::legacy::FocusCommand::direction)
            else {
                eprintln!("{LAYOUT_USAGE}");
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
    let Ok(response) = call_daemon(request, Duration::from_secs(3)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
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
