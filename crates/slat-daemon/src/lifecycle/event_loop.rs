use super::hotkey_tap::{HotkeyTapRetry, hotkey_consume_decision, maybe_recover_hotkey_tap};
use super::logging::log_event;
use super::wiring::{ProductionEngine, WiredDaemon};
use crate::LifecycleConfig;
use crate::assembly::PlatformAssembly;
use crate::engine_loop::{self, InputSender, LoopDemand, MainThreadCall, MainThreadInput};
use crate::hotkey_router::request_for_binding;
use crate::rpc::dispatch_value;
use serde_json::{Value, json};
use slat_ipc::{EngineLoopStatus, RPCMethod, RPCResponse};
use slat_platform_api::legacy::KeyBinding;
use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub(crate) fn install_hotkeys<A: PlatformAssembly>(
    assembly: &A,
    hotkey_bindings: Vec<KeyBinding>,
    call_tx: InputSender,
    shared_engine: &Rc<RefCell<ProductionEngine<A>>>,
    switch_override: &Rc<RefCell<Option<KeyBinding>>>,
    switch_step_delta: &Rc<RefCell<isize>>,
    switch_pending: &Arc<AtomicBool>,
) -> Rc<RefCell<A::Hotkeys>> {
    let hotkeys = assembly.hotkeys(
        hotkey_bindings,
        Box::new({
            let shared_engine = Rc::clone(shared_engine);
            let switch_override = Rc::clone(switch_override);
            let switch_step_delta = Rc::clone(switch_step_delta);
            let switch_pending = Arc::clone(switch_pending);
            move |action| {
                let action_id = action.command.action();
                // A Space switch pumps the main run loop to let its own chord
                // clear the hotkey tap, so this callback can run while the RPC
                // handler already holds the engine. `try_borrow` avoids the
                // panic; `hotkey_consume_decision` then never drops the press.
                let conditional = matches!(
                    action_id,
                    slat_platform_api::legacy::HotkeyAction::Maximize
                        | slat_platform_api::legacy::HotkeyAction::EnterFullscreen
                        | slat_platform_api::legacy::HotkeyAction::ExitFullscreen
                        | slat_platform_api::legacy::HotkeyAction::ToggleFullscreen
                        | slat_platform_api::legacy::HotkeyAction::CloseWindow
                        | slat_platform_api::legacy::HotkeyAction::QuitApp
                );
                let eligibility = shared_engine.try_borrow().ok().and_then(|engine| {
                    conditional.then(|| engine.hotkey_should_consume(action_id))
                });
                let consume = hotkey_consume_decision(action_id, eligibility);
                if consume {
                    if action_id == slat_platform_api::legacy::HotkeyAction::SwitchSpace {
                        // Relative `alt+[` / `alt+]` presses accumulate net steps
                        // instead of overwriting each other; absolute `alt+1..9`
                        // targets replace any pending relative count.
                        match &action.command {
                            slat_platform_api::legacy::HotkeyCommand::SwitchSpace(
                                slat_platform_api::legacy::SpaceTarget::Step(step)
                                | slat_platform_api::legacy::SpaceTarget::StepWrap(step),
                            ) => {
                                let delta = match step {
                                    slat_platform_api::legacy::SpaceStep::Next => 1,
                                    slat_platform_api::legacy::SpaceStep::Prev => -1,
                                };
                                *switch_step_delta.borrow_mut() += delta;
                            }
                            _ => {
                                *switch_step_delta.borrow_mut() = 0;
                            }
                        }
                        *switch_override.borrow_mut() = Some(action);
                        switch_pending.store(true, Ordering::Relaxed);
                        call_tx.wake();
                    } else {
                        let _ = call_tx.send(MainThreadInput::Hotkey(action));
                    }
                }
                consume
            }
        }),
    );
    Rc::new(RefCell::new(hotkeys))
}

pub(crate) fn start_engine_loop<A: PlatformAssembly>(
    assembly: &A,
    wired: WiredDaemon<A>,
    run_config: &LifecycleConfig,
    hotkeys: &Rc<RefCell<A::Hotkeys>>,
) {
    let log_path = run_config.log_path.clone();
    let version = run_config.version.clone();
    let signal_socket_path = run_config.socket_path.clone();
    let hotkeys = Rc::clone(hotkeys);
    let engine_for_pump = Rc::clone(&wired.shared_engine);
    let switch_override = Rc::clone(&wired.switch_override);
    let switch_step_delta = Rc::clone(&wired.switch_step_delta);
    let switch_pending = Arc::clone(&wired.switch_pending);
    let assembly = assembly.clone();
    let mut hotkey_sequence = 0_u64;
    let mut hotkey_tap_retry = HotkeyTapRetry::new();

    engine_loop::start(
        wired.call_rx,
        wired.call_tx,
        wired.loop_hz,
        assembly.main_dispatch(),
        move |input, engine_loop| {
            let now = Instant::now();
            match input {
                MainThreadInput::Rpc(call) => {
                    handle_rpc_input(
                        &assembly,
                        call,
                        &log_path,
                        &version,
                        &hotkeys,
                        &engine_for_pump,
                        engine_loop,
                    );
                }
                MainThreadInput::Hotkey(action) => {
                    hotkey_sequence += 1;
                    let hotkey_action = action.command.action();
                    let is_quit = hotkey_action == slat_platform_api::legacy::HotkeyAction::Quit;
                    if is_quit {
                        assembly.stop_hotkeys(&mut hotkeys.borrow_mut());
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_started",
                            json!({"reason": "hotkey_quit"}),
                        );
                    }
                    let response = dispatch_hotkey_binding(
                        &assembly,
                        action,
                        hotkey_sequence,
                        &log_path,
                        &version,
                        &hotkeys,
                        &engine_for_pump,
                        engine_loop,
                    );
                    if is_quit {
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_completed",
                            json!({
                                "reason": "hotkey_quit",
                                "unrestored": unrestored_count(&response),
                            }),
                        );
                        remove_socket_and_exit(
                            &signal_socket_path,
                            &log_path,
                            &version,
                            json!({"reason": "hotkey_quit"}),
                        );
                    }
                }
                MainThreadInput::WindowFact(change) => {
                    engine_for_pump.borrow_mut().on_window_fact_at(change, now)
                }
                MainThreadInput::SystemEvent(event) => {
                    engine_for_pump.borrow_mut().on_system_event_at(event, now)
                }
                MainThreadInput::StageManager(observation) => engine_for_pump
                    .borrow_mut()
                    .on_stage_manager_observation(observation),
                MainThreadInput::Pointer(event) => {
                    engine_for_pump.borrow_mut().on_pointer_event_at(event, now)
                }
                MainThreadInput::ExitSignal(signal) => {
                    assembly.stop_hotkeys(&mut hotkeys.borrow_mut());
                    log_event(
                        &log_path,
                        &version,
                        "shutdown_restore_started",
                        json!({"reason": "signal", "signal": signal}),
                    );
                    let report = engine_for_pump.borrow_mut().shutdown();
                    log_event(
                        &log_path,
                        &version,
                        "shutdown_restore_completed",
                        json!({
                            "reason": "signal",
                            "signal": signal,
                            "unrestored": report.unrestored,
                        }),
                    );
                    remove_socket_and_exit(
                        &signal_socket_path,
                        &log_path,
                        &version,
                        json!({"reason": "signal", "signal": signal}),
                    );
                }
                MainThreadInput::LoopBoundary => {
                    // Latest target wins (ADR-0039 third revision): a switch
                    // press that arrived while another switch's readback held
                    // the engine waits in the override slot, not in the
                    // channel. Run the newest target here, before the
                    // reconcile tick. The slot is taken and the pending flag
                    // cleared *before* the dispatch, so the dispatched switch
                    // cannot interrupt itself; the engine host hands this
                    // switch the superseded one's target as the gesture
                    // origin, so the steps chain instead of stacking.
                    let superseding_switch = switch_override.borrow_mut().take();
                    let step_delta = std::mem::take(&mut *switch_step_delta.borrow_mut());
                    switch_pending.store(false, Ordering::Relaxed);
                    if let Some(mut binding) = superseding_switch {
                        let (is_relative, wrap) = match binding.command {
                            slat_platform_api::legacy::HotkeyCommand::SwitchSpace(
                                slat_platform_api::legacy::SpaceTarget::Step(_),
                            ) => (true, false),
                            slat_platform_api::legacy::HotkeyCommand::SwitchSpace(
                                slat_platform_api::legacy::SpaceTarget::StepWrap(_),
                            ) => (true, true),
                            _ => (false, false),
                        };
                        let skip_cancelled = is_relative && step_delta == 0;
                        if !skip_cancelled {
                            if is_relative
                                && step_delta.abs() > 1
                                && let Some(target_space) = engine_for_pump
                                    .borrow()
                                    .resolve_multi_step_space(step_delta, wrap)
                            {
                                binding.command =
                                    slat_platform_api::legacy::HotkeyCommand::SwitchSpace(
                                        slat_platform_api::legacy::SpaceTarget::Id(target_space),
                                    );
                            }
                            hotkey_sequence += 1;
                            let _ = dispatch_hotkey_binding(
                                &assembly,
                                binding,
                                hotkey_sequence,
                                &log_path,
                                &version,
                                &hotkeys,
                                &engine_for_pump,
                                engine_loop,
                            );
                        }
                    }
                    maybe_recover_hotkey_tap(
                        &assembly,
                        &hotkeys,
                        &mut hotkey_tap_retry,
                        &log_path,
                        &version,
                    );
                    let mut engine = engine_for_pump.borrow_mut();
                    engine.on_tick_at(now);
                    return LoopDemand {
                        engine_deadline: engine.engine_next_deadline(),
                        platform_deadline: engine.platform_next_deadline(),
                        host_deadline: engine.host_next_deadline(now),
                        dirty: engine.is_tick_dirty(now),
                    };
                }
            }
            LoopDemand::default()
        },
    );
}

fn handle_rpc_input<A: PlatformAssembly>(
    assembly: &A,
    call: MainThreadCall,
    log_path: &Path,
    version: &str,
    hotkeys: &Rc<RefCell<A::Hotkeys>>,
    engine: &Rc<RefCell<ProductionEngine<A>>>,
    engine_loop: &EngineLoopStatus,
) {
    let is_quit = call.request.typed_method() == Some(RPCMethod::Quit);
    log_event(
        log_path,
        version,
        "rpc_received",
        json!({"id": call.request.id, "method": call.request.method}),
    );
    if is_quit {
        assembly.stop_hotkeys(&mut hotkeys.borrow_mut());
        log_event(
            log_path,
            version,
            "shutdown_restore_started",
            json!({"reason": "quit_rpc"}),
        );
    }
    let hotkey_report = assembly.hotkey_start_report(&hotkeys.borrow());
    let response = dispatch_value::<A>(
        &call.request,
        version,
        &mut engine.borrow_mut(),
        engine_loop,
        &hotkey_report,
    );
    if is_quit {
        log_event(
            log_path,
            version,
            "shutdown_restore_completed",
            json!({
                "reason": "quit_rpc",
                "unrestored": unrestored_count(&response),
            }),
        );
    }
    let _ = call.response.send(response);
}

fn dispatch_hotkey_binding<A: PlatformAssembly>(
    assembly: &A,
    binding: KeyBinding,
    hotkey_sequence: u64,
    log_path: &Path,
    version: &str,
    hotkeys: &Rc<RefCell<A::Hotkeys>>,
    engine: &Rc<RefCell<ProductionEngine<A>>>,
    engine_loop: &EngineLoopStatus,
) -> RPCResponse {
    let hotkey_action = binding.command.action();
    let request = request_for_binding(binding, format!("hotkey-{hotkey_sequence}"));
    let method = request.method.clone();
    log_event(
        log_path,
        version,
        "hotkey_action",
        json!({"action": hotkey_action.as_str(), "method": method}),
    );
    let hotkey_report = assembly.hotkey_start_report(&hotkeys.borrow());
    let response = dispatch_value::<A>(
        &request,
        version,
        &mut engine.borrow_mut(),
        engine_loop,
        &hotkey_report,
    );
    log_event(
        log_path,
        version,
        "hotkey_action_result",
        json!({
            "action": hotkey_action.as_str(),
            "method": method,
            "success": response.success,
            "error": response.error,
            "data": response.data,
        }),
    );
    response
}

fn unrestored_count(response: &RPCResponse) -> u64 {
    response
        .data
        .as_ref()
        .and_then(|data| data.get("unrestored"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn remove_socket_and_exit(socket_path: &Path, log_path: &Path, version: &str, fields: Value) -> ! {
    if let Err(error) = fs::remove_file(socket_path) {
        log_event(
            log_path,
            version,
            "socket_cleanup_error",
            json!({"error": error.to_string()}),
        );
    }
    log_event(log_path, version, "stopped", fields);
    std::process::exit(0);
}
