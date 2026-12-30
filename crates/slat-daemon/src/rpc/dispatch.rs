use super::admission::{RpcAdmission, rpc_admission};
use super::parse::{
    LayoutRequest, SwapRequest, parse_display_target, parse_floating_move, parse_follow,
    parse_follow_with_default, parse_layout_request, parse_space_target, parse_swap_request,
    parse_window_id,
};
use super::payload::{
    directional_hotkey_response, insert_outcome_payload, note_layout_deferral,
    profile_outcome_payload, swap_outcome_payload,
};
use super::space_lifecycle::dispatch_space_lifecycle;
use super::status::{DaemonStatusSnapshot, status_payload};
use crate::assembly::PlatformAssembly;
use crate::lifecycle::wiring::ProductionEngine;
use serde_json::json;
use slat_ipc::{EngineLoopStatus, RPCMethod, RPCRequest, RPCResponse};
use slat_platform_api::HotkeyStartReport;
use std::collections::HashMap;

pub(crate) fn dispatch_value<A: PlatformAssembly>(
    request: &RPCRequest,
    version: &str,
    engine: &mut ProductionEngine<A>,
    engine_loop: &EngineLoopStatus,
    hotkey_tap: &HotkeyStartReport,
) -> RPCResponse {
    let Some(method) = request.typed_method() else {
        return RPCResponse::failure(
            request.id.clone(),
            format!("Unknown RPC method '{}'", request.method),
        );
    };
    match rpc_admission(
        Some(method),
        engine.is_floating_geometry_settling(),
        engine.pause_reason(),
    ) {
        RpcAdmission::Unknown => {
            return RPCResponse::failure(
                request.id.clone(),
                format!("Unknown RPC method '{}'", request.method),
            );
        }
        RpcAdmission::Busy => {
            return RPCResponse::failure(
                request.id.clone(),
                "Server is busy applying floating geometry",
            );
        }
        RpcAdmission::GeometryBusy => {
            return RPCResponse::success(request.id.clone(), json!({"outcome": "busy"}));
        }
        RpcAdmission::Paused(reason) => {
            return RPCResponse::failure(
                request.id.clone(),
                format!("Paused by Stage Manager (pauseReason={})", reason.as_str()),
            );
        }
        RpcAdmission::Handle => {}
    }
    match method {
        RPCMethod::Status => RPCResponse::success(
            request.id.clone(),
            status_payload(DaemonStatusSnapshot {
                version: version.to_string(),
                tiling_enabled: engine.tiling_enabled(),
                effective_tiling_enabled: engine.effective_tiling_enabled(),
                pause_reason: engine.pause_reason(),
                tiled_count: engine.tiled_window_count(),
                floating_count: engine.floating_window_count(),
                focused_window_id: engine.focused_window_id(),
                focus_display_id: engine.current_focus_display_id(),
                engine_loop: engine.engine_loop_status(engine_loop.clone()),
                hotkey_tap: hotkey_tap.clone(),
            }),
        ),
        RPCMethod::Reconcile => {
            // An explicit user request outranks a live native drag (ADR-0032:
            // the user asked for exactly this convergence, even mid-drag).
            // Clearing the press and forcing the gate open here makes `slat
            // reconcile` the leak remedy the drag-gate contract promises; the
            // hotkey rides the same RPC. Without it a queued request would
            // never drain, because `request_manual` only queues behind a
            // closed gate.
            engine.force_release_drag_gate();
            #[cfg(debug_assertions)]
            if std::env::var_os("SLAT_E2E_QUEUE_RECONCILE").is_some() {
                engine.close_drag_gate_for_e2e();
            }
            let outcome = engine.request_reconcile();
            RPCResponse::success(request.id.clone(), json!({"status": outcome.as_str()}))
        }
        RPCMethod::Rescue => match engine.rescue_checked() {
            Ok(outcome) => RPCResponse::success(
                request.id.clone(),
                json!({
                    "status": "rescued",
                    "scanned": outcome.scanned,
                    "offscreen": outcome.offscreen,
                    "moved": outcome.moved,
                    "unreadable": outcome.unreadable(),
                }),
            ),
            Err(error) => RPCResponse::failure(request.id.clone(), error.to_string()),
        },
        RPCMethod::Toggle => {
            let result = engine.execute(slat_domain::EngineCommand::Toggle);
            let deferred = engine.layout_deferred();
            let response = match result {
                slat_domain::EngineCommandResult::Toggled { tiling_enabled } => {
                    RPCResponse::success(request.id.clone(), json!({"tiling": tiling_enabled}))
                }
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Toggle command returned a non-toggle result",
                ),
            };
            note_layout_deferral(response, deferred)
        }
        RPCMethod::Maximize => {
            let result = engine.execute(slat_domain::EngineCommand::Maximize);
            let deferred = engine.layout_deferred();
            let response = match result {
                slat_domain::EngineCommandResult::Maximized { outcome } => {
                    RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
                }
                slat_domain::EngineCommandResult::Paused { reason } => RPCResponse::failure(
                    request.id.clone(),
                    format!("Paused by Stage Manager (pauseReason={})", reason.as_str()),
                ),
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Maximize command returned an unexpected result",
                ),
            };
            note_layout_deferral(response, deferred)
        }
        RPCMethod::EnterFullscreen => {
            dispatch_fullscreen::<A>(request, engine, slat_domain::EngineCommand::EnterFullscreen)
        }
        RPCMethod::ExitFullscreen => {
            dispatch_fullscreen::<A>(request, engine, slat_domain::EngineCommand::ExitFullscreen)
        }
        RPCMethod::ToggleFullscreen => dispatch_fullscreen::<A>(
            request,
            engine,
            slat_domain::EngineCommand::ToggleFullscreen,
        ),
        RPCMethod::CloseWindow => {
            dispatch_window_action::<A>(request, engine, slat_domain::EngineCommand::CloseWindow)
        }
        RPCMethod::QuitApp => {
            dispatch_window_action::<A>(request, engine, slat_domain::EngineCommand::QuitApp)
        }
        RPCMethod::Layout => dispatch_layout::<A>(request, engine),
        RPCMethod::Focus => dispatch_focus::<A>(request, engine),
        RPCMethod::Swap => dispatch_swap::<A>(request, engine),
        RPCMethod::MoveWindow => {
            let direction = match parse_floating_direction(request.params.as_ref(), "move") {
                Ok(direction) => direction,
                Err(message) => return RPCResponse::failure(request.id.clone(), message),
            };
            let outcome = engine
                .move_floating(direction)
                .map(|outcome| outcome.to_string())
                .unwrap_or_else(|| "noFloatingFocus".into());
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome}))
        }
        RPCMethod::FloatingMove => {
            let command = match parse_floating_move(request.params.as_ref()) {
                Ok(command) => command,
                Err(message) => return RPCResponse::failure(request.id.clone(), message),
            };
            let outcome = engine.move_floating_by(command.dx, command.dy);
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome.to_string()}))
        }
        RPCMethod::ResizeWindow => {
            let direction = match parse_floating_direction(request.params.as_ref(), "resize") {
                Ok(direction) => direction,
                Err(message) => return RPCResponse::failure(request.id.clone(), message),
            };
            let outcome = engine
                .resize_floating(direction)
                .map(|outcome| outcome.to_string())
                .unwrap_or_else(|| "noFloatingFocus".into());
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome}))
        }
        RPCMethod::ToggleFloating => {
            let result = engine.execute(slat_domain::EngineCommand::ToggleFloating);
            let deferred = engine.layout_deferred();
            let response = match result {
                slat_domain::EngineCommandResult::ToggledFloating { layer } => {
                    RPCResponse::success(
                        request.id.clone(),
                        json!({
                            "layer": layer.map(slat_domain::WindowClass::as_str).unwrap_or("none")
                        }),
                    )
                }
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Toggle floating returned a non-layer result",
                ),
            };
            note_layout_deferral(response, deferred)
        }
        RPCMethod::Tree => RPCResponse::success(request.id.clone(), engine.tree_payload()),
        RPCMethod::Dump => match serde_json::to_value(engine.dump_snapshot()) {
            Ok(snapshot) => RPCResponse::success(request.id.clone(), snapshot),
            Err(error) => RPCResponse::failure(
                request.id.clone(),
                format!("Could not serialize dump snapshot: {error}"),
            ),
        },
        RPCMethod::RulesExplain => {
            let Some(window_id) = parse_window_id(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "rulesExplain requires a numeric 'windowId' parameter",
                );
            };
            match serde_json::to_value(engine.explain_rule_window(window_id)) {
                Ok(report) => RPCResponse::success(request.id.clone(), report),
                Err(error) => RPCResponse::failure(
                    request.id.clone(),
                    format!("Could not serialize rule explanation: {error}"),
                ),
            }
        }
        RPCMethod::RulesUndo => {
            let Some(window_id) = parse_window_id(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "rulesUndo requires a numeric 'windowId' parameter",
                );
            };
            match serde_json::to_value(engine.undo_rule_window(window_id)) {
                Ok(report) => RPCResponse::success(request.id.clone(), report),
                Err(error) => RPCResponse::failure(
                    request.id.clone(),
                    format!("Could not serialize rule undo report: {error}"),
                ),
            }
        }
        RPCMethod::SwitchSpace => {
            let Some(target) = parse_space_target(request.params.as_ref(), false) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "switchSpace requires exactly one of 'direction', 'spaceId', or 'index'",
                );
            };
            let outcome = engine.switch_space_target(target);
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
        }
        RPCMethod::CreateSpace | RPCMethod::DestroySpace | RPCMethod::MoveSpace => {
            dispatch_space_lifecycle::<A>(method, request, engine)
        }
        RPCMethod::MoveContainerToSpace => {
            let Some(target) = parse_space_target(request.params.as_ref(), true) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "moveContainerToSpace requires exactly one of 'direction', 'spaceId', or 'index'",
                );
            };
            let Some(follow) = parse_follow_with_default(request.params.as_ref(), true) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "Invalid 'follow' parameter; expected true or false",
                );
            };
            let outcome = engine.move_focused_container_to_space(target, follow);
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
        }
        RPCMethod::FocusDisplay => {
            let Some(target) = parse_display_target(request.params.as_ref(), false) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "focusDisplay requires exactly one of 'direction' or 'displayId'",
                );
            };
            let outcome = engine.focus_display_target(target);
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
        }
        RPCMethod::MoveContainerToDisplay => {
            let Some(target) = parse_display_target(request.params.as_ref(), true) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "moveContainerToDisplay requires exactly one of 'direction' or 'displayId'",
                );
            };
            let Some(follow) = parse_follow(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "Invalid 'follow' parameter; expected true or false",
                );
            };
            let outcome = engine.move_focused_container_to_display(target, follow);
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
        }
        RPCMethod::Quit => {
            let report = engine.shutdown();
            RPCResponse::success(
                request.id.clone(),
                json!({"status": "shutting_down", "unrestored": report.unrestored}),
            )
        }
    }
}

pub(crate) fn fullscreen_response(
    id: String,
    result: slat_domain::EngineCommandResult,
) -> RPCResponse {
    match result {
        slat_domain::EngineCommandResult::Fullscreen { outcome } => {
            RPCResponse::success(id, json!({"outcome": outcome.as_str()}))
        }
        _ => RPCResponse::failure(id, "Fullscreen command returned an unexpected result"),
    }
}

fn dispatch_fullscreen<A: PlatformAssembly>(
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
    command: slat_domain::EngineCommand,
) -> RPCResponse {
    fullscreen_response(request.id.clone(), engine.execute(command))
}

pub(crate) fn window_action_response(
    id: String,
    result: slat_domain::EngineCommandResult,
) -> RPCResponse {
    match result {
        slat_domain::EngineCommandResult::CloseWindow { outcome } => {
            RPCResponse::success(id, json!({"outcome": outcome.as_str()}))
        }
        slat_domain::EngineCommandResult::QuitApp { outcome } => {
            RPCResponse::success(id, json!({"outcome": outcome.as_str()}))
        }
        _ => RPCResponse::failure(id, "Window action command returned an unexpected result"),
    }
}

fn dispatch_window_action<A: PlatformAssembly>(
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
    command: slat_domain::EngineCommand,
) -> RPCResponse {
    window_action_response(request.id.clone(), engine.execute(command))
}

fn dispatch_layout<A: PlatformAssembly>(
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
) -> RPCResponse {
    let Some(layout) = parse_layout_request(request.params.as_ref()) else {
        return RPCResponse::failure(
            request.id.clone(),
            "Layout requires a valid swap, insert, profileSet, reset, or undoReset request",
        );
    };
    let command = match layout {
        LayoutRequest::Swap(direction) => slat_domain::EngineCommand::Swap(direction),
        LayoutRequest::DirectionalHotkey(direction) => {
            let outcome = engine.execute_directional_hotkey(direction);
            let deferred = engine.layout_deferred();
            return note_layout_deferral(
                directional_hotkey_response(request.id.clone(), outcome),
                deferred,
            );
        }
        LayoutRequest::InsertWindow { window_id, slot } => {
            let Some(logical) = engine.identity.logical_id_for_surface(window_id) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    format!("window #{} is not a known logical window", window_id.0),
                );
            };
            slat_domain::EngineCommand::Insert {
                window_id: logical,
                slot,
            }
        }
        LayoutRequest::InsertFocused(edge) => slat_domain::EngineCommand::InsertFocused(edge),
        LayoutRequest::ProfileSet { slot, ratio } => {
            slat_domain::EngineCommand::SetSlotProfileRatio { slot, ratio }
        }
        LayoutRequest::Ratio(action) => slat_domain::EngineCommand::AdjustLayoutRatio(action),
        LayoutRequest::ProfileReset => slat_domain::EngineCommand::ResetSlotProfile,
        LayoutRequest::ProfileUndoReset => slat_domain::EngineCommand::UndoSlotProfileReset,
    };
    let result = engine.execute(command);
    let deferred = engine.layout_deferred();
    let response = match result {
        slat_domain::EngineCommandResult::Swapped { outcome } => {
            RPCResponse::success(request.id.clone(), swap_outcome_payload(outcome))
        }
        slat_domain::EngineCommandResult::Inserted { outcome } => {
            RPCResponse::success(request.id.clone(), insert_outcome_payload(outcome))
        }
        slat_domain::EngineCommandResult::SlotProfileEdited { outcome } => {
            RPCResponse::success(request.id.clone(), profile_outcome_payload(outcome))
        }
        _ => RPCResponse::failure(request.id.clone(), "Layout returned an invalid result"),
    };
    note_layout_deferral(response, deferred)
}

fn dispatch_focus<A: PlatformAssembly>(
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
) -> RPCResponse {
    let raw_direction = request
        .params
        .as_ref()
        .and_then(|params| params.get("direction"))
        .map(String::as_str)
        .unwrap_or("right");
    let Some(command) = slat_domain::FocusCommand::parse(raw_direction) else {
        return RPCResponse::failure(
            request.id.clone(),
            format!("Unknown focus direction '{raw_direction}'"),
        );
    };
    match engine.execute(slat_domain::EngineCommand::Focus {
        command,
        floating_entry: None,
    }) {
        slat_domain::EngineCommandResult::Focused { focused_window, .. } => RPCResponse::success(
            request.id.clone(),
            json!({
                "focusedWindow": focused_window
                    .map(|window_id| window_id.0.to_string())
                    .unwrap_or_else(|| "none".into()),
            }),
        ),
        _ => RPCResponse::failure(
            request.id.clone(),
            "Focus command returned a non-focus result",
        ),
    }
}

fn dispatch_swap<A: PlatformAssembly>(
    request: &RPCRequest,
    engine: &mut ProductionEngine<A>,
) -> RPCResponse {
    let Some(swap) = parse_swap_request(request.params.as_ref()) else {
        return RPCResponse::failure(
            request.id.clone(),
            "Swap requires exactly one of 'direction' or paired 'containerA'/'containerB' parameters",
        );
    };
    let command = match swap {
        SwapRequest::Direction(direction) => slat_domain::EngineCommand::Swap(direction),
        SwapRequest::WindowDirection(direction) => slat_domain::EngineCommand::Swap(direction),
        SwapRequest::Containers(container_a, container_b) => {
            slat_domain::EngineCommand::SwapContainers {
                container_a,
                container_b,
            }
        }
    };
    let result = engine.execute(command);
    let deferred = engine.layout_deferred();
    let response = match result {
        slat_domain::EngineCommandResult::Swapped { outcome } => {
            RPCResponse::success(request.id.clone(), swap_outcome_payload(outcome))
        }
        _ => RPCResponse::failure(
            request.id.clone(),
            "Swap command returned a non-swap result",
        ),
    };
    note_layout_deferral(response, deferred)
}

fn parse_floating_direction(
    params: Option<&HashMap<String, String>>,
    action_label: &str,
) -> Result<slat_domain::FocusDirection, String> {
    let raw_direction = params
        .and_then(|params| params.get("direction"))
        .map(String::as_str)
        .unwrap_or("right");
    slat_domain::FocusCommand::parse(raw_direction)
        .and_then(slat_domain::FocusCommand::direction)
        .ok_or_else(|| format!("Unknown {action_label} direction '{raw_direction}'"))
}
