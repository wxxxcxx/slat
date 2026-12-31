use crate::engine_host::DirectionalHotkeyOutcome;
use serde_json::{Value, json};
use slat_ipc::RPCResponse;

pub(crate) fn profile_outcome_payload(
    outcome: slat_platform_api::legacy::SlotProfileEditOutcome,
) -> Value {
    match outcome {
        slat_platform_api::legacy::SlotProfileEditOutcome::Applied => json!({"status": "applied"}),
        _ => json!({"outcome": outcome.as_str()}),
    }
}

pub(crate) fn insert_outcome_payload(
    outcome: Result<usize, slat_platform_api::legacy::WindowInsertError>,
) -> Value {
    match outcome {
        Ok(slot) => json!({"status": "inserted", "slot": slot}),
        Err(error) => json!({"outcome": error.as_str()}),
    }
}

/// A layout command's model result is not the same claim as "the geometry is
/// on screen". When the command's immediate layout skipped a window whose live
/// facts were unreadable, the daemon keeps the scheduler dirty and retries on
/// the next reconcile; the response must say `layout: deferred` instead of
/// implying the write landed.
pub(crate) fn note_layout_deferral(mut response: RPCResponse, deferred: bool) -> RPCResponse {
    if deferred && let Some(data) = response.data.as_mut() {
        data["layout"] = json!("deferred");
    }
    response
}

pub(crate) fn directional_hotkey_response(
    id: String,
    outcome: DirectionalHotkeyOutcome,
) -> RPCResponse {
    match outcome {
        DirectionalHotkeyOutcome::Paused(reason) => RPCResponse::failure(
            id,
            format!("Paused by Stage Manager (pauseReason={})", reason.as_str()),
        ),
        DirectionalHotkeyOutcome::UnexpectedResult => {
            RPCResponse::failure(id, "Directional hotkey returned an unexpected result")
        }
        DirectionalHotkeyOutcome::FloatingMove(outcome) => {
            RPCResponse::success(id, json!({"outcome": outcome.to_string()}))
        }
        DirectionalHotkeyOutcome::Swapped(outcome) => {
            RPCResponse::success(id, swap_outcome_payload(outcome))
        }
        DirectionalHotkeyOutcome::NoFocus => {
            RPCResponse::success(id, json!({"outcome": "noFocusedContainer"}))
        }
    }
}

pub(crate) fn swap_outcome_payload(
    outcome: slat_platform_api::legacy::ContainerSwapOutcome,
) -> Value {
    match outcome {
        slat_platform_api::legacy::ContainerSwapOutcome::Swapped {
            container_a,
            container_b,
        } => json!({
            "status": "swapped",
            "containerA": slat_platform_api::legacy::ContainerId::tiling(container_a).to_string(),
            "containerB": slat_platform_api::legacy::ContainerId::tiling(container_b).to_string(),
        }),
        slat_platform_api::legacy::ContainerSwapOutcome::Rejected(rejection) => {
            json!({"outcome": rejection.as_str()})
        }
    }
}
