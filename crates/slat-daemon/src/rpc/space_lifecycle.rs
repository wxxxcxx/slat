use super::parse::{parse_destroy_space_target, parse_move_space_target};
use crate::assembly::PlatformAssembly;
use crate::lifecycle::wiring::ProductionEngine;
use serde_json::{Value, json};
use slat_ipc::{RPCMethod, RPCRequest, RPCResponse};

pub(crate) fn dispatch_space_lifecycle<A: PlatformAssembly>(
    method: RPCMethod,
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
) -> RPCResponse {
    match method {
        RPCMethod::CreateSpace => {
            let outcome = engine.create_space();
            RPCResponse::success(request.id.clone(), create_space_payload(outcome))
        }
        RPCMethod::DestroySpace => {
            let Some(target) = parse_destroy_space_target(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "destroySpace accepts only 'spaceId' or 'index', or no parameters for current",
                );
            };
            let outcome = engine.destroy_space(target);
            RPCResponse::success(request.id.clone(), destroy_space_payload(outcome))
        }
        RPCMethod::MoveSpace => {
            let Some(target) = parse_move_space_target(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "moveSpace requires exactly one of 'direction' (prev|next) or 'index'",
                );
            };
            let outcome = engine.move_space(target);
            RPCResponse::success(request.id.clone(), move_space_payload(outcome))
        }
        _ => RPCResponse::failure(
            request.id.clone(),
            format!("{} is not a Space lifecycle method", request.method),
        ),
    }
}

fn create_space_payload(outcome: slat_platform_api::legacy::CreateSpaceOutcome) -> Value {
    let mut payload = json!({"outcome": outcome.as_str()});
    if let slat_platform_api::legacy::CreateSpaceOutcome::Created(id) = outcome {
        payload["spaceId"] = json!(id.0);
    }
    payload
}

fn destroy_space_payload(outcome: slat_platform_api::legacy::DestroySpaceOutcome) -> Value {
    let mut payload = json!({"outcome": outcome.as_str()});
    if let slat_platform_api::legacy::DestroySpaceOutcome::Destroyed(id) = outcome {
        payload["spaceId"] = json!(id.0);
    }
    payload
}

fn move_space_payload(outcome: slat_platform_api::legacy::MoveSpaceOutcome) -> Value {
    let mut payload = json!({"outcome": outcome.as_str()});
    match outcome {
        slat_platform_api::legacy::MoveSpaceOutcome::Moved { space_id, index } => {
            payload["spaceId"] = json!(space_id.0);
            payload["index"] = json!(index);
        }
        slat_platform_api::legacy::MoveSpaceOutcome::NoChange(space_id) => {
            payload["spaceId"] = json!(space_id.0);
        }
        _ => {}
    }
    payload
}
