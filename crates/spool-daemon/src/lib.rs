#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Spool daemon lifecycle and main-thread orchestration.

#![forbid(unsafe_code)]

mod debug_seam;
mod engine_host;
mod engine_loop;
mod hotkey_router;
mod level_dispatch;
mod profile_store;
mod snapshot_worker;
mod standin_host;

use debug_seam::e2e_empty_desktop;
use engine_host::{
    DirectionalHotkeyOutcome, EngineHost, EngineHostDependencies, EngineUiPorts, FileDiagnostics,
};
use engine_loop::{MainThreadCall, MainThreadInput};
use hotkey_router::request_for_binding;
use level_dispatch::{LevelDispatchBackdrop, SharedInteraction};
use profile_store::{SlotProfileStore, production_path};
use serde_json::{Value, json};
use snapshot_worker::ThreadedSnapshotWorker;
use spool_config::{discover_user, load_startup_document, report_discovery};
use spool_domain::{
    PointerEventObserving, StageManagerObserving, StandInControlsPresentationSpec,
    StandInPresentationSpec, SystemEventObserving, WindowObserving,
};
use spool_ipc::{
    EngineLoopStatus, RPC_SCHEMA, RPCMethod, RPCRequest, RPCResponse, ReceiveOutcome, RpcServer,
};
use spool_platform::{
    GlobalHotkeyManager, HotkeyStartReport, InstanceLock, SystemCapture, SystemDesktop,
    SystemEventSources, SystemInteraction, SystemPointerInput, SystemStageManagerObserver,
    SystemStandInPresenter, SystemUnderlay, SystemWindowObserver, SystemWindowWriter,
    install_exit_signal_sources, run_appkit_accessory,
};
use standin_host::ManagedStandIns;
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "lifecycle-shell-v1";
const DIRECTIONAL_HOTKEY_OPERATION: &str = "directionalHotkey";
const RATIO_CYCLE_OPERATION: &str = "ratioCycle";
const RATIO_GROW_OPERATION: &str = "ratioGrow";
const RATIO_SHRINK_OPERATION: &str = "ratioShrink";
const MAIN_THREAD_RPC_TIMEOUT: Duration = Duration::from_secs(3);
const LONG_MAIN_THREAD_RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the daemon re-attempts a global-hotkey tap that could not be
/// created at boot, until the process gains the missing trust.
const HOTKEY_TAP_RETRY_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct LifecycleConfig {
    pub socket_path: PathBuf,
    pub log_path: PathBuf,
    pub version: String,
}

impl LifecycleConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        log_path: impl Into<PathBuf>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            socket_path: socket_path.into(),
            log_path: log_path.into(),
            version: version.into(),
        }
    }
}

pub fn run(config: LifecycleConfig) -> Result<(), String> {
    ensure_parent(&config.socket_path)?;
    ensure_parent(&config.log_path)?;
    let config_path = match std::env::var_os("SPOOL_CONFIG_PATH") {
        Some(path) => PathBuf::from(path),
        None => {
            let discovery = discover_user();
            report_discovery(&discovery);
            discovery.selected_path().to_path_buf()
        }
    };
    let document = load_startup_document(&config_path);
    let layout_config: spool_domain::LayoutConfig = document.layout;
    let rule_set = document.rule_set;
    let profile_path = std::env::var_os("SPOOL_PROFILE_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| production_path(&config_path));
    log_event(
        &config.log_path,
        &config.version,
        "start",
        json!({
            "socket": config.socket_path,
            "log": config.log_path,
            "config": config_path,
            "profiles": profile_path,
            "configSpacePadding": {
                "top": layout_config.space_padding.top,
                "bottom": layout_config.space_padding.bottom,
                "left": layout_config.space_padding.left,
                "right": layout_config.space_padding.right,
            },
            "configContainerPadding": layout_config.container_padding,
            "keyBindings": layout_config.key_bindings.len(),
            "windowRules": rule_set.rules.len(),
            "windowRulesEnabled": rule_set.enabled,
        }),
    );

    let lock_path = PathBuf::from(format!("{}.lock", config.socket_path.display()));
    let _instance_lock = InstanceLock::acquire(&lock_path).map_err(|error| {
        log_event(
            &config.log_path,
            &config.version,
            "duplicate_rejected",
            json!({"reason": error}),
        );
        error
    })?;

    let run_config = config.clone();
    let engine_config = layout_config.clone();
    run_appkit_accessory(move || {
        log_event(
            &run_config.log_path,
            &run_config.version,
            "appkit_ready",
            json!({"activationPolicy": "accessory"}),
        );

        let server = RpcServer::bind(&run_config.socket_path).map_err(|error| {
            log_event(
                &run_config.log_path,
                &run_config.version,
                "bind_failed",
                json!({"socket": run_config.socket_path, "error": error.to_string()}),
            );
            format!(
                "bind Local IPC socket {}: {error}",
                run_config.socket_path.display()
            )
        })?;

        // Bind the socket before touching any real window: a fatal IPC setup
        // failure must not leave the desktop half-retiled by a daemon that can
        // never serve commands. The accept loop starts only after engine setup.
        let (call_tx, call_rx) = mpsc::channel();
        let mut observer = SystemWindowObserver::new();
        let observer_tx = call_tx.clone();
        observer.set_on_change(Some(Box::new(move |change| {
            let _ = observer_tx.send(MainThreadInput::WindowFact(change));
        })));
        let mut events = SystemEventSources::new();
        let event_tx = call_tx.clone();
        events.set_on_event(Some(Box::new(move |event| {
            let _ = event_tx.send(MainThreadInput::SystemEvent(event));
        })));
        let mut pointer = SystemPointerInput::new();
        let pointer_tx = call_tx.clone();
        let pointer_log_path = run_config.log_path.clone();
        let pointer_version = run_config.version.clone();
        let debug_pointer = crate::debug_seam::pointer_debug_enabled();
        pointer.set_on_pointer_event(Some(Box::new(move |event| {
            if debug_pointer {
                let fields = match &event {
                    spool_domain::PointerEvent::MouseDown { origin, point, .. } => {
                        json!({"kind": "down", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                    }
                    spool_domain::PointerEvent::MouseDragged { origin, point } => {
                        json!({"kind": "drag", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                    }
                    spool_domain::PointerEvent::MouseMoved { origin, point } => {
                        json!({"kind": "move", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                    }
                    spool_domain::PointerEvent::MouseUp { origin, point, .. } => {
                        json!({"kind": "up", "origin": format!("{origin:?}"), "x": point.x, "y": point.y})
                    }
                };
                log_event(&pointer_log_path, &pointer_version, "pointer_event", fields);
            }
            let _ = pointer_tx.send(MainThreadInput::Pointer(event));
        })));
        let mut stage_manager = SystemStageManagerObserver::new();
        let stage_manager_tx = call_tx.clone();
        stage_manager.set_on_change(Some(Box::new(move |observation| {
            let _ = stage_manager_tx.send(MainThreadInput::StageManager(observation));
        })));
        let backdrop_presentation =
            spool_domain::BackdropPresentationSpec::from_config(&engine_config.backdrop);
        let interaction_presentation = spool_domain::InteractionPresentationSpec::default();
        let desktop_diagnostics = || {
            FileDiagnostics::new(
                run_config.log_path.clone(),
                spool_domain::DiagnosticCategory::Desktop,
            )
        };
        // The private input shape is proven once for the process. Its
        // conclusion decides whether the Underlay draws handles at all: without
        // it the panel still paints bands but draws no handle and installs no
        // shape, so no invisible hit area and no second presenter exists.
        let band = Rc::new(RefCell::new(
            SystemUnderlay::new_with_diagnostics(
                backdrop_presentation,
                interaction_presentation,
                Box::new(desktop_diagnostics()),
            )
            .map_err(|error| {
                log_event(
                    &run_config.log_path,
                    &run_config.version,
                    "backdrop_failed",
                    json!({"error": error}),
                );
                format!("create underlay panels: {error}")
            })?,
        ));
        let interaction = Rc::new(RefCell::new(
            SystemInteraction::new_with_diagnostics(
                interaction_presentation,
                backdrop_presentation,
                Box::new(desktop_diagnostics()),
            )
            .map_err(|error| {
                log_event(
                    &run_config.log_path,
                    &run_config.version,
                    "interaction_overlay_failed",
                    json!({"error": error}),
                );
                format!("create interaction overlays: {error}")
            })?,
        ));
        let interaction_port = Box::new(SharedInteraction::new(
            Rc::clone(&band),
            Rc::clone(&interaction),
        ));
        // The composition root owns both presenters and dispatches each
        // backdrop surface by its presentation level (D2). The daemon call
        // sites stay `present(space, surfaces)`.
        let backdrop = LevelDispatchBackdrop::new(band, interaction, backdrop_presentation);

        let standin_presentation = StandInPresentationSpec {
            corner_radius: engine_config.window_corner_radius,
            ..StandInPresentationSpec::default()
        };
        let presenter = SystemStandInPresenter::new(
            SystemDesktop::new(),
            standin_presentation,
            StandInControlsPresentationSpec::from_config(&engine_config.standin_controls),
        )?;
        let snapshots = ThreadedSnapshotWorker::new(
            engine_config.snapshot_refresh_interval_ms,
            SystemDesktop::new(),
            SystemCapture::new(),
            FileDiagnostics::new(
                run_config.log_path.clone(),
                spool_domain::DiagnosticCategory::Capture,
            ),
        );
        let standins = ManagedStandIns::new(
            Box::new(presenter),
            Box::new(snapshots),
            Box::new(SystemWindowWriter::new()),
            // The landing decision reads the same live facts the engine does:
            // a read failure keeps the cover up instead of exposing a hole.
            Box::new(SystemDesktop::new()),
            Box::new(SystemDesktop::new()),
            // Split Handle drag suppresses the aspect-drift parking linkage for
            // the windows it covers (ADR-0040); that decision is diagnosable in
            // the stand-in Space's own category.
            Box::new(FileDiagnostics::new(
                run_config.log_path.clone(),
                spool_domain::DiagnosticCategory::StandinSpace,
            )),
        );
        let hotkey_bindings = engine_config.key_bindings.clone();
        let loop_hz = engine_config.loop_hz;
        // Latest target wins for Space-switch hotkeys (ADR-0039 third
        // revision): a press that lands while another switch is still in its
        // readback parks the newest binding here instead of the input channel
        // (rapid presses collapse to the last target) and raises
        // `switch_pending`, which the in-flight switch's readback watches so
        // it stops waiting and hands its target to the superseding switch as
        // the gesture origin. The superseding dispatch then chains its steps
        // from that target — immediately, not after the previous transition
        // lands — which is what keeps redirection instant without stacking
        // steps. The flag must stay in sync with the slot: true exactly while
        // the slot holds an unprocessed switch request.
        let switch_override: Rc<RefCell<Option<spool_domain::KeyBinding>>> =
            Rc::new(RefCell::new(None));
        let switch_pending = Arc::new(AtomicBool::new(false));
        let mut engine_desktop = SystemDesktop::with_diagnostics(Arc::new(FileDiagnostics::new(
            run_config.log_path.clone(),
            spool_domain::DiagnosticCategory::Desktop,
        )));
        engine_desktop.set_switch_interrupt(Some(Arc::clone(&switch_pending)));
        let mut engine = EngineHost::new(
            engine_config,
            EngineHostDependencies {
                // The engine's desktop reads every snapshot generation, so it
                // is the one that records applications `AXWindows` left
                // unenumerated because their windows are on another Space.
                desktop: engine_desktop,
                writer: SystemWindowWriter::new(),
                diagnostics: FileDiagnostics::new(
                    run_config.log_path.clone(),
                    spool_domain::DiagnosticCategory::Engine,
                ),
                desktop_diagnostics: FileDiagnostics::new(
                    run_config.log_path.clone(),
                    spool_domain::DiagnosticCategory::Desktop,
                ),
                standin_diagnostics: FileDiagnostics::new(
                    run_config.log_path.clone(),
                    spool_domain::DiagnosticCategory::StandinSpace,
                ),
                observer: Box::new(observer),
                events: Box::new(events),
                pointer: Box::new(pointer),
                stage_manager: Box::new(stage_manager),
                ui: EngineUiPorts::new(Box::new(standins), Box::new(backdrop), interaction_port),
                profile_store: SlotProfileStore::at(profile_path),
            },
        );
        engine.set_rule_set(rule_set);
        engine.set_pending_switch_slot(Rc::clone(&switch_override));
        // Shutdown restore moves different applications concurrently: each
        // Accessibility request is answered on its owner's main thread, so a
        // pid is the unit that can overlap. Unit tests and probes keep the
        // sequential path by never installing this runner.
        engine.enable_parallel_restore();
        #[cfg(debug_assertions)]
        if e2e_empty_desktop()
            || e2e_focus_tree()
            || e2e_floating_tree()
            || crate::debug_seam::focus_display_probe()
        {
            engine.disable_desktop_io_for_e2e();
        }
        #[cfg(debug_assertions)]
        if e2e_empty_desktop() {
            engine.start_stage_manager_for_e2e();
        }
        if let Some(window_ids) = restore_probe_window_ids() {
            engine.seed_restore_probe_windows(&window_ids);
            if let Some((space, window_id)) = restore_probe_target_window() {
                engine.seed_restore_probe_window_in_space(space, window_id);
            }
        } else if e2e_focus_tree() {
            engine.seed_focus_tree_for_e2e();
        } else if e2e_floating_tree() {
            engine.set_e2e_geometry_outcomes(e2e_geometry_outcomes());
            engine.seed_floating_tree_for_e2e();
        } else if !e2e_empty_desktop() {
            engine.start();
        }

        let shared_engine = Rc::new(RefCell::new(engine));
        let hotkeys = Rc::new(RefCell::new(GlobalHotkeyManager::new(hotkey_bindings, {
            let hotkey_tx = call_tx.clone();
            let shared_engine = Rc::clone(&shared_engine);
            let switch_override = Rc::clone(&switch_override);
            let switch_pending = Arc::clone(&switch_pending);
            move |action| {
                let action_id = action.command.action();
                // A Space switch pumps the main run loop to let its own chord
                // clear the hotkey tap, so this callback can run while the RPC
                // handler already holds the engine. `try_borrow` avoids the
                // panic; `hotkey_consume_decision` then never drops the press.
                let maximize_eligible = shared_engine.try_borrow().ok().and_then(|engine| {
                    (action_id == spool_domain::HotkeyAction::Maximize)
                        .then(|| engine.hotkey_should_consume(action_id))
                });
                let consume = hotkey_consume_decision(action_id, maximize_eligible);
                if consume {
                    if action_id == spool_domain::HotkeyAction::SwitchSpace {
                        // A switch press redirects the in-flight switch
                        // immediately: park only the newest binding in the
                        // override slot and raise the flag the in-flight
                        // readback watches (ADR-0039 third revision). The
                        // superseding dispatch chains its steps from the
                        // in-flight target, so a repeated same-key press
                        // adds zero steps and cannot drift.
                        *switch_override.borrow_mut() = Some(action);
                        switch_pending.store(true, Ordering::Relaxed);
                    } else {
                        let _ = hotkey_tx.send(MainThreadInput::Hotkey(action));
                    }
                }
                consume
            }
        })));
        let hotkeys_for_pump = Rc::clone(&hotkeys);
        let engine_for_pump = Rc::clone(&shared_engine);
        engine_loop::start(call_rx, call_tx.clone(), loop_hz, {
            let log_path = run_config.log_path.clone();
            let version = run_config.version.clone();
            let signal_socket_path = run_config.socket_path.clone();
            let hotkeys = hotkeys_for_pump;
            let switch_override = Rc::clone(&switch_override);
            let switch_pending = Arc::clone(&switch_pending);
            let mut hotkey_sequence = 0_u64;
            let mut hotkey_tap_retry = HotkeyTapRetry::new();
            move |input, engine_loop| match input {
                MainThreadInput::Rpc(call) => {
                    let is_quit = call.request.typed_method() == Some(RPCMethod::Quit);
                    log_event(
                        &log_path,
                        &version,
                        "rpc_received",
                        json!({"id": call.request.id, "method": call.request.method}),
                    );
                    if is_quit {
                        hotkeys.borrow_mut().stop();
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_started",
                            json!({"reason": "quit_rpc"}),
                        );
                    }
                    let hotkey_report = hotkeys.borrow().start_report();
                    let response = dispatch_value(
                        &call.request,
                        &version,
                        &mut engine_for_pump.borrow_mut(),
                        engine_loop,
                        &hotkey_report,
                    );
                    if is_quit {
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_completed",
                            json!({
                                "reason": "quit_rpc",
                                "unrestored": response
                                    .data
                                    .as_ref()
                                    .and_then(|data| data.get("unrestored"))
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0),
                            }),
                        );
                    }
                    let _ = call.response.send(response);
                }
                MainThreadInput::Hotkey(action) => {
                    hotkey_sequence += 1;
                    let hotkey_action = action.command.action();
                    let request = request_for_binding(action, format!("hotkey-{hotkey_sequence}"));
                    let method = request.method.clone();
                    log_event(
                        &log_path,
                        &version,
                        "hotkey_action",
                        json!({"action": hotkey_action.as_str(), "method": method}),
                    );
                    if hotkey_action == spool_domain::HotkeyAction::Quit {
                        hotkeys.borrow_mut().stop();
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_started",
                            json!({"reason": "hotkey_quit"}),
                        );
                    }
                    let hotkey_report = hotkeys.borrow().start_report();
                    let response = dispatch_value(
                        &request,
                        &version,
                        &mut engine_for_pump.borrow_mut(),
                        engine_loop,
                        &hotkey_report,
                    );
                    log_event(
                        &log_path,
                        &version,
                        "hotkey_action_result",
                        json!({
                            "action": hotkey_action.as_str(),
                            "method": method,
                            "success": response.success,
                            "error": response.error,
                            "data": response.data,
                        }),
                    );
                    if hotkey_action == spool_domain::HotkeyAction::Quit {
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_completed",
                            json!({
                                "reason": "hotkey_quit",
                                "unrestored": response
                                    .data
                                    .as_ref()
                                    .and_then(|data| data.get("unrestored"))
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0),
                            }),
                        );
                        if let Err(error) = fs::remove_file(&signal_socket_path) {
                            log_event(
                                &log_path,
                                &version,
                                "socket_cleanup_error",
                                json!({"error": error.to_string()}),
                            );
                        }
                        log_event(
                            &log_path,
                            &version,
                            "stopped",
                            json!({"reason": "hotkey_quit"}),
                        );
                        std::process::exit(0);
                    }
                }
                MainThreadInput::WindowFact(change) => {
                    engine_for_pump.borrow_mut().on_window_fact(change)
                }
                MainThreadInput::SystemEvent(event) => {
                    engine_for_pump.borrow_mut().on_system_event(event)
                }
                MainThreadInput::StageManager(observation) => engine_for_pump
                    .borrow_mut()
                    .on_stage_manager_observation(observation),
                MainThreadInput::Pointer(event) => {
                    engine_for_pump.borrow_mut().on_pointer_event(event)
                }
                MainThreadInput::ExitSignal(signal) => {
                    hotkeys.borrow_mut().stop();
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
                    if let Err(error) = fs::remove_file(&signal_socket_path) {
                        log_event(
                            &log_path,
                            &version,
                            "socket_cleanup_error",
                            json!({"error": error.to_string()}),
                        );
                    }
                    log_event(
                        &log_path,
                        &version,
                        "stopped",
                        json!({"reason": "signal", "signal": signal}),
                    );
                    std::process::exit(0);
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
                    switch_pending.store(false, Ordering::Relaxed);
                    if let Some(binding) = superseding_switch {
                        hotkey_sequence += 1;
                        let hotkey_action = binding.command.action();
                        let request =
                            request_for_binding(binding, format!("hotkey-{hotkey_sequence}"));
                        let method = request.method.clone();
                        log_event(
                            &log_path,
                            &version,
                            "hotkey_action",
                            json!({"action": hotkey_action.as_str(), "method": method}),
                        );
                        let hotkey_report = hotkeys.borrow().start_report();
                        let response = dispatch_value(
                            &request,
                            &version,
                            &mut engine_for_pump.borrow_mut(),
                            engine_loop,
                            &hotkey_report,
                        );
                        log_event(
                            &log_path,
                            &version,
                            "hotkey_action_result",
                            json!({
                                "action": hotkey_action.as_str(),
                                "method": method,
                                "success": response.success,
                                "error": response.error,
                                "data": response.data,
                            }),
                        );
                    }
                    maybe_recover_hotkey_tap(&hotkeys, &mut hotkey_tap_retry, &log_path, &version);
                    engine_for_pump.borrow_mut().on_tick()
                }
            }
        });

        let hotkey_report = hotkeys.borrow_mut().start();
        log_event(
            &run_config.log_path,
            &run_config.version,
            "hotkeys_started",
            json!({
                "tapCreated": hotkey_report.tap_created,
                "localMonitorActive": hotkey_report.local_monitor_active,
                "tapError": hotkey_report.tap_error,
                "localMonitorError": hotkey_report.local_monitor_error,
            }),
        );

        let signal_tx = call_tx.clone();
        let signal_sources = install_exit_signal_sources(move |signal| {
            let _ = signal_tx.send(MainThreadInput::ExitSignal(signal));
        })?;
        log_event(
            &run_config.log_path,
            &run_config.version,
            "ipc_ready",
            json!({"socket": run_config.socket_path}),
        );
        let listener_log = run_config.log_path.clone();
        let listener_version = run_config.version.clone();
        thread::spawn(move || accept_loop(server, call_tx, listener_log, listener_version));
        log_event(
            &run_config.log_path,
            &run_config.version,
            "run_loop_enter",
            json!({}),
        );
        Ok((signal_sources, hotkeys))
    })
}

fn accept_loop(
    server: RpcServer,
    call_tx: mpsc::Sender<MainThreadInput>,
    log_path: PathBuf,
    version: String,
) {
    loop {
        let mut connection = match server.accept() {
            Ok(connection) => connection,
            Err(error) => {
                log_event(
                    &log_path,
                    &version,
                    "connection_error",
                    json!({"error": error.to_string()}),
                );
                continue;
            }
        };

        let request = match connection.receive() {
            Ok(ReceiveOutcome::Empty) => continue,
            Ok(ReceiveOutcome::InvalidPayload) => {
                let response = RPCResponse::failure("unknown", "Invalid JSON-RPC request payload");
                let _ = connection.respond(&response);
                continue;
            }
            Ok(ReceiveOutcome::Request(request)) => request,
            Err(error) => {
                log_event(
                    &log_path,
                    &version,
                    "connection_error",
                    json!({"error": error.to_string()}),
                );
                continue;
            }
        };

        let request_id = request.id.clone();
        let method = request.method.clone();
        let typed_method = request.typed_method();
        let is_quit = typed_method == Some(RPCMethod::Quit);
        let response_timeout = rpc_response_timeout(typed_method);
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        if call_tx
            .send(MainThreadInput::Rpc(MainThreadCall {
                request,
                response: response_tx,
            }))
            .is_err()
        {
            let response = RPCResponse::failure(request_id, "Daemon main thread is unavailable");
            let _ = connection.respond(&response);
            continue;
        }

        let response = match response_rx.recv_timeout(response_timeout) {
            Ok(response) => response,
            Err(error) => RPCResponse::failure(
                request_id.clone(),
                format!("Daemon main thread did not answer: {error}"),
            ),
        };
        #[cfg(debug_assertions)]
        if is_quit
            && let Some(milliseconds) = std::env::var("SPOOL_E2E_QUIT_RESPONSE_DELAY_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
        {
            thread::sleep(Duration::from_millis(milliseconds));
        }
        let response_written = match connection.respond(&response) {
            Ok(()) => true,
            Err(error) => {
                log_event(
                    &log_path,
                    &version,
                    "response_write_failed",
                    json!({"id": request_id, "method": method, "error": error.to_string()}),
                );
                false
            }
        };
        if response_written {
            log_event(
                &log_path,
                &version,
                "rpc_answered",
                json!({
                    "id": request_id,
                    "method": method,
                    "success": response.success,
                    "error": response.error,
                }),
            );
        }

        // Quit cleanup is driven by the accepted command, not by whether the
        // client is still present to read its response. The engine has already
        // completed the one restore before this listener writes back.
        if is_quit {
            if let Err(error) = server.remove_socket() {
                log_event(
                    &log_path,
                    &version,
                    "socket_cleanup_error",
                    json!({"error": error.to_string()}),
                );
            }
            log_event(
                &log_path,
                &version,
                "stopped",
                json!({"reason": "quit_rpc"}),
            );
            std::process::exit(0);
        }
    }
}

fn rpc_response_timeout(method: Option<RPCMethod>) -> Duration {
    match method {
        Some(RPCMethod::Maximize) => MAIN_THREAD_RPC_TIMEOUT,
        Some(
            RPCMethod::Reconcile
            | RPCMethod::Rescue
            | RPCMethod::SwitchSpace
            | RPCMethod::MoveContainerToSpace
            | RPCMethod::MoveContainerToDisplay
            | RPCMethod::RulesUndo
            | RPCMethod::Quit,
        ) => LONG_MAIN_THREAD_RPC_TIMEOUT,
        _ => MAIN_THREAD_RPC_TIMEOUT,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RpcAdmission {
    Handle,
    Busy,
    GeometryBusy,
    Paused(spool_domain::PauseReason),
    Unknown,
}

fn rpc_blocked_while_paused(method: RPCMethod) -> bool {
    matches!(
        method,
        RPCMethod::Maximize
            | RPCMethod::Reconcile
            | RPCMethod::Focus
            | RPCMethod::Swap
            | RPCMethod::Layout
            | RPCMethod::Rescue
            | RPCMethod::MoveWindow
            | RPCMethod::FloatingMove
            | RPCMethod::ResizeWindow
            | RPCMethod::ToggleFloating
            | RPCMethod::SwitchSpace
            | RPCMethod::MoveContainerToSpace
            | RPCMethod::FocusDisplay
            | RPCMethod::MoveContainerToDisplay
            | RPCMethod::RulesUndo
    )
}

fn rpc_admission(
    method: Option<RPCMethod>,
    settling: bool,
    pause_reason: Option<spool_domain::PauseReason>,
) -> RpcAdmission {
    let Some(method) = method else {
        return RpcAdmission::Unknown;
    };
    if let Some(reason) = pause_reason
        && rpc_blocked_while_paused(method)
    {
        return RpcAdmission::Paused(reason);
    }
    if !settling
        || matches!(
            method,
            RPCMethod::Status | RPCMethod::Reconcile | RPCMethod::Dump | RPCMethod::RulesExplain
        )
    {
        return RpcAdmission::Handle;
    }
    if matches!(
        method,
        RPCMethod::MoveWindow | RPCMethod::FloatingMove | RPCMethod::ResizeWindow
    ) {
        return RpcAdmission::GeometryBusy;
    }
    RpcAdmission::Busy
}

struct DaemonStatusSnapshot {
    version: String,
    tiling_enabled: bool,
    effective_tiling_enabled: bool,
    pause_reason: Option<spool_domain::PauseReason>,
    tiled_count: usize,
    floating_count: usize,
    focused_window_id: Option<spool_domain::WindowId>,
    /// The display the engine currently treats as the focus display (§3.5).
    /// `null` means the display inventory was unreadable, not "no display".
    focus_display_id: Option<spool_domain::DisplayId>,
    engine_loop: EngineLoopStatus,
    /// The daemon process's own global-hotkey tap state. This is the truth
    /// about whether global chords are intercepted: the CLI's local
    /// Accessibility read describes the CLI's process, not this daemon's.
    hotkey_tap: HotkeyStartReport,
}

fn status_payload(snapshot: DaemonStatusSnapshot) -> Value {
    let DaemonStatusSnapshot {
        version,
        tiling_enabled,
        effective_tiling_enabled,
        pause_reason,
        tiled_count,
        floating_count,
        focused_window_id,
        focus_display_id,
        engine_loop,
        hotkey_tap,
    } = snapshot;
    json!({
        "daemon": "running",
        "version": version,
        "schema": RPC_SCHEMA,
        "tilingEnabled": tiling_enabled,
        "effectiveTilingEnabled": effective_tiling_enabled,
        "pauseReason": pause_reason
            .map(spool_domain::PauseReason::as_str)
            .unwrap_or("none"),
        "managedWindows": (tiled_count + floating_count).to_string(),
        "tiledWindows": tiled_count.to_string(),
        "floatingWindows": floating_count.to_string(),
        "focusedWindowID": focused_window_id
            .map(|window_id| window_id.0.to_string())
            .unwrap_or_else(|| "none".into()),
        "focusDisplayID": focus_display_id.map(|display_id| display_id.0),
        "engineLoop": engine_loop,
        "hotkeyTapCreated": hotkey_tap.tap_created,
        "hotkeyLocalMonitorActive": hotkey_tap.local_monitor_active,
        "hotkeyTapError": hotkey_tap.tap_error,
    })
}

fn dispatch_value(
    request: &RPCRequest,
    version: &str,
    engine: &mut EngineHost<
        spool_platform::SystemDesktop,
        spool_platform::SystemWindowWriter,
        FileDiagnostics,
    >,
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
            // Clearing the press and forcing the gate open here makes `spool
            // reconcile` the leak remedy the drag-gate contract promises; the
            // hotkey rides the same RPC. Without it a queued request would
            // never drain, because `request_manual` only queues behind a
            // closed gate.
            engine.force_release_drag_gate();
            #[cfg(debug_assertions)]
            if std::env::var_os("SPOOL_E2E_QUEUE_RECONCILE").is_some() {
                engine.close_drag_gate_for_e2e();
            }
            let outcome = engine.request_reconcile();
            RPCResponse::success(request.id.clone(), json!({"status": outcome.as_str()}))
        }
        RPCMethod::Rescue => {
            let outcome = engine.rescue();
            RPCResponse::success(
                request.id.clone(),
                json!({
                    "status": "rescued",
                    "scanned": outcome.scanned,
                    "offscreen": outcome.offscreen,
                    "moved": outcome.moved,
                    "unreadable": outcome.unreadable(),
                }),
            )
        }
        RPCMethod::Toggle => {
            let result = engine.execute(spool_domain::EngineCommand::Toggle);
            let deferred = engine.layout_deferred();
            let response = match result {
                spool_domain::EngineCommandResult::Toggled { tiling_enabled } => {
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
            let result = engine.execute(spool_domain::EngineCommand::Maximize);
            let deferred = engine.layout_deferred();
            let response = match result {
                spool_domain::EngineCommandResult::Maximized { outcome } => {
                    RPCResponse::success(request.id.clone(), json!({"outcome": outcome.as_str()}))
                }
                spool_domain::EngineCommandResult::Paused { reason } => RPCResponse::failure(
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
        RPCMethod::Layout => {
            let Some(layout) = parse_layout_request(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "Layout requires a valid swap, insert, profileSet, reset, or undoReset request",
                );
            };
            let command = match layout {
                LayoutRequest::Swap(direction) => spool_domain::EngineCommand::Swap(direction),
                LayoutRequest::DirectionalHotkey(direction) => {
                    let outcome = engine.execute_directional_hotkey(direction);
                    let deferred = engine.layout_deferred();
                    return note_layout_deferral(
                        directional_hotkey_response(request.id.clone(), outcome),
                        deferred,
                    );
                }
                LayoutRequest::InsertWindow { window_id, slot } => {
                    spool_domain::EngineCommand::Insert { window_id, slot }
                }
                LayoutRequest::InsertFocused(edge) => {
                    spool_domain::EngineCommand::InsertFocused(edge)
                }
                LayoutRequest::ProfileSet { slot, ratio } => {
                    spool_domain::EngineCommand::SetSlotProfileRatio { slot, ratio }
                }
                LayoutRequest::Ratio(action) => {
                    spool_domain::EngineCommand::AdjustLayoutRatio(action)
                }
                LayoutRequest::ProfileReset => spool_domain::EngineCommand::ResetSlotProfile,
                LayoutRequest::ProfileUndoReset => {
                    spool_domain::EngineCommand::UndoSlotProfileReset
                }
            };
            let result = engine.execute(command);
            let deferred = engine.layout_deferred();
            let response = match result {
                spool_domain::EngineCommandResult::Swapped { outcome } => {
                    RPCResponse::success(request.id.clone(), swap_outcome_payload(outcome))
                }
                spool_domain::EngineCommandResult::Inserted { outcome } => {
                    RPCResponse::success(request.id.clone(), insert_outcome_payload(outcome))
                }
                spool_domain::EngineCommandResult::SlotProfileEdited { outcome } => {
                    RPCResponse::success(request.id.clone(), profile_outcome_payload(outcome))
                }
                _ => RPCResponse::failure(request.id.clone(), "Layout returned an invalid result"),
            };
            note_layout_deferral(response, deferred)
        }
        RPCMethod::Focus => {
            let raw_direction = request
                .params
                .as_ref()
                .and_then(|params| params.get("direction"))
                .map(String::as_str)
                .unwrap_or("right");
            let Some(command) = spool_domain::FocusCommand::parse(raw_direction) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    format!("Unknown focus direction '{raw_direction}'"),
                );
            };
            match engine.execute(spool_domain::EngineCommand::Focus {
                command,
                floating_entry: None,
            }) {
                spool_domain::EngineCommandResult::Focused { focused_window, .. } => {
                    RPCResponse::success(
                        request.id.clone(),
                        json!({
                            "focusedWindow": focused_window
                                .map(|window_id| window_id.0.to_string())
                                .unwrap_or_else(|| "none".into()),
                        }),
                    )
                }
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Focus command returned a non-focus result",
                ),
            }
        }
        RPCMethod::Swap => {
            let Some(swap) = parse_swap_request(request.params.as_ref()) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "Swap requires exactly one of 'direction' or paired 'containerA'/'containerB' parameters",
                );
            };
            let command = match swap {
                SwapRequest::Direction(direction) => spool_domain::EngineCommand::Swap(direction),
                SwapRequest::WindowDirection(direction) => {
                    spool_domain::EngineCommand::Swap(direction)
                }
                SwapRequest::Containers(container_a, container_b) => {
                    spool_domain::EngineCommand::SwapContainers {
                        container_a,
                        container_b,
                    }
                }
            };
            let result = engine.execute(command);
            let deferred = engine.layout_deferred();
            let response = match result {
                spool_domain::EngineCommandResult::Swapped { outcome } => {
                    RPCResponse::success(request.id.clone(), swap_outcome_payload(outcome))
                }
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Swap command returned a non-swap result",
                ),
            };
            note_layout_deferral(response, deferred)
        }
        RPCMethod::MoveWindow => {
            let raw_direction = request
                .params
                .as_ref()
                .and_then(|params| params.get("direction"))
                .map(String::as_str)
                .unwrap_or("right");
            let Some(direction) = spool_domain::FocusCommand::parse(raw_direction)
                .and_then(spool_domain::FocusCommand::direction)
            else {
                return RPCResponse::failure(
                    request.id.clone(),
                    format!("Unknown move direction '{raw_direction}'"),
                );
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
            let raw_direction = request
                .params
                .as_ref()
                .and_then(|params| params.get("direction"))
                .map(String::as_str)
                .unwrap_or("right");
            let Some(direction) = spool_domain::FocusCommand::parse(raw_direction)
                .and_then(spool_domain::FocusCommand::direction)
            else {
                return RPCResponse::failure(
                    request.id.clone(),
                    format!("Unknown resize direction '{raw_direction}'"),
                );
            };
            let outcome = engine
                .resize_floating(direction)
                .map(|outcome| outcome.to_string())
                .unwrap_or_else(|| "noFloatingFocus".into());
            RPCResponse::success(request.id.clone(), json!({"outcome": outcome}))
        }
        RPCMethod::ToggleFloating => {
            let result = engine.execute(spool_domain::EngineCommand::ToggleFloating);
            let deferred = engine.layout_deferred();
            let response = match result {
                spool_domain::EngineCommandResult::ToggledFloating { layer } => {
                    RPCResponse::success(
                        request.id.clone(),
                        json!({
                            "layer": layer.map(spool_domain::WindowClass::as_str).unwrap_or("none")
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
        RPCMethod::MoveContainerToSpace => {
            let Some(target) = parse_space_target(request.params.as_ref(), true) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "moveContainerToSpace requires exactly one of 'direction', 'spaceId', or 'index'",
                );
            };
            let Some(follow) = parse_follow(request.params.as_ref()) else {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwapRequest {
    Direction(spool_domain::FocusDirection),
    WindowDirection(spool_domain::FocusDirection),
    Containers(spool_domain::ContainerId, spool_domain::ContainerId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LayoutRequest {
    Swap(spool_domain::FocusDirection),
    DirectionalHotkey(spool_domain::FocusDirection),
    InsertWindow {
        window_id: spool_domain::WindowId,
        slot: usize,
    },
    InsertFocused(spool_domain::ChainEdge),
    ProfileSet {
        slot: usize,
        ratio: f64,
    },
    Ratio(spool_domain::LayoutRatioAction),
    ProfileReset,
    ProfileUndoReset,
}

fn parse_layout_request(
    params: Option<&std::collections::HashMap<String, String>>,
) -> Option<LayoutRequest> {
    let params = params?;
    match (params.get("operation").map(String::as_str), params.len()) {
        (Some("swap"), 2) => params
            .get("direction")
            .and_then(|direction| spool_domain::FocusCommand::parse(direction))
            .and_then(spool_domain::FocusCommand::direction)
            .map(LayoutRequest::Swap),
        (Some(DIRECTIONAL_HOTKEY_OPERATION), 2) => params
            .get("direction")
            .and_then(|direction| spool_domain::FocusCommand::parse(direction))
            .and_then(spool_domain::FocusCommand::direction)
            .map(LayoutRequest::DirectionalHotkey),
        (Some("insert"), 3) => {
            let window_id = spool_domain::WindowId(params.get("windowId")?.parse().ok()?);
            let slot = params.get("slot")?.parse().ok()?;
            Some(LayoutRequest::InsertWindow { window_id, slot })
        }
        (Some("insert"), 2) => match params.get("edge").map(String::as_str) {
            Some("first") => Some(LayoutRequest::InsertFocused(spool_domain::ChainEdge::First)),
            Some("last") => Some(LayoutRequest::InsertFocused(spool_domain::ChainEdge::Last)),
            _ => None,
        },
        (Some("profileSet"), 3) => {
            let slot = params.get("slot")?.parse().ok()?;
            let ratio = params.get("ratio")?.parse().ok()?;
            spool_domain::SlotProfile::is_valid_ratio(ratio)
                .then_some(LayoutRequest::ProfileSet { slot, ratio })
        }
        (Some(RATIO_CYCLE_OPERATION), 1) => {
            Some(LayoutRequest::Ratio(spool_domain::LayoutRatioAction::Cycle))
        }
        (Some(RATIO_GROW_OPERATION), 1) => {
            Some(LayoutRequest::Ratio(spool_domain::LayoutRatioAction::Grow))
        }
        (Some(RATIO_SHRINK_OPERATION), 1) => Some(LayoutRequest::Ratio(
            spool_domain::LayoutRatioAction::Shrink,
        )),
        (Some("reset"), 1) => Some(LayoutRequest::ProfileReset),
        (Some("undoReset"), 1) => Some(LayoutRequest::ProfileUndoReset),
        _ => None,
    }
}

fn profile_outcome_payload(outcome: spool_domain::SlotProfileEditOutcome) -> Value {
    match outcome {
        spool_domain::SlotProfileEditOutcome::Applied => json!({"status": "applied"}),
        _ => json!({"outcome": outcome.as_str()}),
    }
}

fn insert_outcome_payload(outcome: Result<usize, spool_domain::WindowInsertError>) -> Value {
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
fn note_layout_deferral(mut response: RPCResponse, deferred: bool) -> RPCResponse {
    if deferred && let Some(data) = response.data.as_mut() {
        data["layout"] = json!("deferred");
    }
    response
}

/// Tracks the daemon-side retries of a global-hotkey tap that failed to start.
struct HotkeyTapRetry {
    last_attempt: Option<Instant>,
    recovered_logged: bool,
}

impl HotkeyTapRetry {
    fn new() -> Self {
        Self {
            last_attempt: None,
            recovered_logged: false,
        }
    }

    /// Whether another tap attempt is due now: never for a created tap, at
    /// most once per retry interval otherwise. The first degraded observation
    /// is immediate, so a grant that arrives seconds after boot is picked up
    /// without waiting a full interval.
    fn due(&mut self, report: &HotkeyStartReport, now: Instant) -> bool {
        if report.tap_created {
            return false;
        }
        let due = match self.last_attempt {
            None => true,
            Some(last) => now.duration_since(last) >= HOTKEY_TAP_RETRY_INTERVAL,
        };
        if due {
            self.last_attempt = Some(now);
        }
        due
    }
}

/// Re-create the global-hotkey tap when the boot-time attempt failed.
///
/// A daemon whose `CGEventTapCreate` failed keeps running with only the local
/// monitor: no global chord is ever intercepted, and the foreground
/// application receives the characters the bindings were supposed to swallow.
/// When the process gains the missing Accessibility grant while running (the
/// user flips the switch in System Settings), the tap can be created without
/// restarting the daemon; the recovery is logged once so the log records the
/// transition instead of every retry.
fn maybe_recover_hotkey_tap(
    hotkeys: &Rc<RefCell<GlobalHotkeyManager>>,
    retry: &mut HotkeyTapRetry,
    log_path: &Path,
    version: &str,
) {
    if !retry.due(&hotkeys.borrow().start_report(), Instant::now()) {
        return;
    }
    let report = hotkeys.borrow_mut().ensure_session_tap();
    if report.tap_created && !retry.recovered_logged {
        retry.recovered_logged = true;
        log_event(
            log_path,
            version,
            "hotkey_tap_recovered",
            json!({
                "tapCreated": report.tap_created,
                "localMonitorActive": report.local_monitor_active,
            }),
        );
    }
}

/// Decide whether a matched hotkey is consumed, given what the engine could
/// report about `Maximize` eligibility.
///
/// Every action except `Maximize` is consumed unconditionally. `Maximize` is
/// consumed unless the engine positively said the focused window is not
/// managed; `None` (the engine was already mutably borrowed by another
/// main-thread callback) also consumes, because leaking the press to the app
/// underneath is worse than reusing the previous eligibility answer. A Space
/// switch now pumps the main run loop, so that engaged-engine case is reachable
/// and must not panic or drop the hotkey.
fn hotkey_consume_decision(
    action: spool_domain::HotkeyAction,
    maximize_eligible: Option<bool>,
) -> bool {
    if action != spool_domain::HotkeyAction::Maximize {
        return true;
    }
    maximize_eligible.unwrap_or(true)
}

fn parse_swap_request(
    params: Option<&std::collections::HashMap<String, String>>,
) -> Option<SwapRequest> {
    let params = params?;
    if params.len() == 1
        && let Some(direction) = params.get("direction")
    {
        return spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(SwapRequest::Direction);
    }
    if params.len() == 2
        && params.get("scope").map(String::as_str) == Some("window")
        && let Some(direction) = params.get("direction")
    {
        return spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(SwapRequest::WindowDirection);
    }
    if params.len() == 2
        && let Some(container_a) = params.get("containerA")
        && let Some(container_b) = params.get("containerB")
    {
        return Some(SwapRequest::Containers(
            container_a.parse().ok()?,
            container_b.parse().ok()?,
        ));
    }
    None
}

fn directional_hotkey_response(id: String, outcome: DirectionalHotkeyOutcome) -> RPCResponse {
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

fn swap_outcome_payload(outcome: spool_domain::ContainerSwapOutcome) -> Value {
    match outcome {
        spool_domain::ContainerSwapOutcome::Swapped {
            container_a,
            container_b,
        } => json!({
            "status": "swapped",
            "containerA": spool_domain::ContainerId::tiling(container_a).to_string(),
            "containerB": spool_domain::ContainerId::tiling(container_b).to_string(),
        }),
        spool_domain::ContainerSwapOutcome::Rejected(rejection) => {
            json!({"outcome": rejection.as_str()})
        }
    }
}

fn parse_space_target(
    params: Option<&std::collections::HashMap<String, String>>,
    allow_follow: bool,
) -> Option<spool_domain::SpaceTarget> {
    let params = params?;
    if params.keys().any(|key| {
        !(matches!(key.as_str(), "direction" | "spaceId" | "index")
            || allow_follow && key == "follow")
    }) {
        return None;
    }
    let direction = params.get("direction");
    let space_id = params.get("spaceId");
    let index = params.get("index");
    match (direction, space_id, index) {
        (Some(direction), None, None) => match direction.as_str() {
            "next" => Some(spool_domain::SpaceTarget::Step(
                spool_domain::SpaceStep::Next,
            )),
            "prev" => Some(spool_domain::SpaceTarget::Step(
                spool_domain::SpaceStep::Prev,
            )),
            _ => None,
        },
        (None, Some(space_id), None) => space_id
            .parse::<u64>()
            .ok()
            .map(|id| spool_domain::SpaceTarget::Id(spool_domain::SpaceId(id))),
        (None, None, Some(index)) => index
            .parse::<usize>()
            .ok()
            .filter(|index| *index > 0)
            .map(spool_domain::SpaceTarget::Index),
        _ => None,
    }
}

fn parse_display_target(
    params: Option<&std::collections::HashMap<String, String>>,
    allow_follow: bool,
) -> Option<spool_domain::DisplayTarget> {
    let params = params?;
    if params.keys().any(|key| {
        !(matches!(key.as_str(), "direction" | "displayId") || allow_follow && key == "follow")
    }) {
        return None;
    }
    let direction = params.get("direction");
    let display_id = params.get("displayId");
    match (direction, display_id) {
        (Some(direction), None) => spool_domain::FocusCommand::parse(direction)
            .and_then(spool_domain::FocusCommand::direction)
            .map(spool_domain::DisplayTarget::Direction),
        (None, Some(display_id)) if !display_id.is_empty() => Some(
            spool_domain::DisplayTarget::Id(spool_domain::DisplayId(display_id.clone())),
        ),
        _ => None,
    }
}

fn parse_window_id(
    params: Option<&std::collections::HashMap<String, String>>,
) -> Option<spool_domain::WindowId> {
    let params = params?;
    if params.keys().any(|key| key != "windowId") {
        return None;
    }
    params
        .get("windowId")?
        .parse::<u32>()
        .ok()
        .map(spool_domain::WindowId)
}

fn parse_follow(params: Option<&std::collections::HashMap<String, String>>) -> Option<bool> {
    match params
        .and_then(|params| params.get("follow"))
        .map(String::as_str)
    {
        None | Some("false") => Some(false),
        Some("true") => Some(true),
        Some(_) => None,
    }
}

fn parse_floating_move(
    params: Option<&std::collections::HashMap<String, String>>,
) -> Result<spool_ipc::FloatingMove, String> {
    let params = params.ok_or_else(|| {
        "floatingMove requires exactly two finite numbers: 'dx' and 'dy'".to_string()
    })?;
    if params.len() != 2
        || params
            .keys()
            .any(|key| !matches!(key.as_str(), "dx" | "dy"))
    {
        return Err("floatingMove requires exactly two finite numbers: 'dx' and 'dy'".into());
    }
    let dx = params
        .get("dx")
        .ok_or_else(|| "floatingMove is missing 'dx'".to_string())?
        .parse::<f64>()
        .map_err(|_| "floatingMove 'dx' must be a finite number".to_string())?;
    let dy = params
        .get("dy")
        .ok_or_else(|| "floatingMove is missing 'dy'".to_string())?
        .parse::<f64>()
        .map_err(|_| "floatingMove 'dy' must be a finite number".to_string())?;
    spool_ipc::FloatingMove::new(dx, dy)
        .ok_or_else(|| "floatingMove 'dx' and 'dy' must be finite numbers".to_string())
}

fn restore_probe_window_ids() -> Option<Vec<spool_domain::WindowId>> {
    crate::debug_seam::system_probe_window_ids().map(|window_ids| window_ids.into_iter().collect())
}

fn restore_probe_target_window() -> Option<(spool_domain::SpaceId, spool_domain::WindowId)> {
    #[cfg(debug_assertions)]
    {
        let space = std::env::var("SPOOL_SYSTEM_PROBE_TARGET_SPACE_ID")
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
            .map(spool_domain::SpaceId)?;
        let window_id = std::env::var("SPOOL_SYSTEM_PROBE_TARGET_WINDOW_ID")
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
            .map(spool_domain::WindowId)?;
        Some((space, window_id))
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

fn e2e_focus_tree() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_E2E_FOCUS_TREE").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

fn e2e_floating_tree() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_E2E_FLOATING_TREE").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[cfg(debug_assertions)]
fn e2e_geometry_outcomes() -> Vec<spool_domain::GeometryOutcome> {
    std::env::var("SPOOL_E2E_FLOATING_GEOMETRY")
        .unwrap_or_default()
        .split(',')
        .filter_map(|word| match word.trim() {
            "applied" => Some(spool_domain::GeometryOutcome::Applied),
            "refused" => Some(spool_domain::GeometryOutcome::Refused),
            _ => None,
        })
        .collect()
}

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    Ok(())
}

fn log_event(log_path: &Path, version: &str, stage: &str, fields: Value) {
    let entry = json!({
        "ts": format!("{:.6}", unix_time()),
        "schema": SCHEMA,
        "subsystem": "com.spool",
        "category": "ipc",
        "version": version,
        "pid": std::process::id(),
        "stage": stage,
        "fields": fields,
    });
    append_json_line(log_path, &entry);
}

fn append_json_line(path: &Path, value: &Value) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut line = serde_json::to_vec(value).unwrap_or_default();
        line.push(b'\n');
        let _ = file.write_all(&line);
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::{
        DaemonStatusSnapshot, HOTKEY_TAP_RETRY_INTERVAL, HotkeyTapRetry, RpcAdmission,
        note_layout_deferral, parse_display_target, parse_floating_move, parse_follow,
        parse_space_target, rpc_admission, rpc_response_timeout, status_payload,
    };
    use serde_json::json;
    use spool_ipc::{EngineLoopStatus, RPCMethod, RPCResponse};
    use spool_platform::HotkeyStartReport;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    fn hotkey_tap_report(tap_created: bool) -> HotkeyStartReport {
        HotkeyStartReport {
            tap_created,
            local_monitor_active: !tap_created,
            tap_error: (!tap_created).then(|| "CGEventTap creation failed".to_string()),
            local_monitor_error: None,
        }
    }

    #[test]
    fn layout_deferral_keeps_the_model_result_and_says_geometry_did_not_land() {
        let inserted = RPCResponse::success("1", json!({"status": "inserted", "slot": 0}));

        let deferred = note_layout_deferral(inserted.clone(), true);
        assert_eq!(
            deferred.data,
            Some(json!({"status": "inserted", "slot": 0, "layout": "deferred"}))
        );

        let landed = note_layout_deferral(inserted, false);
        assert_eq!(
            landed.data,
            Some(json!({"status": "inserted", "slot": 0})),
            "a landed layout must not grow a new field"
        );

        let failed = note_layout_deferral(RPCResponse::failure("2", "no window"), true);
        assert!(failed.data.is_none(), "a failure has no layout to defer");
    }

    #[test]
    fn status_payload_exposes_engine_loop_metrics() {
        let engine_loop = EngineLoopStatus {
            target_hz: 60,
            actual_hz: 59.5,
            completed_loops: 120,
            overrun_loops: 3,
            last_frame_milliseconds: 12.5,
            max_frame_milliseconds: 31.25,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: std::collections::BTreeMap::from([
                ("windowAppeared".into(), 2),
                ("windowVanished".into(), 1),
            ]),
            completed_reconciles: 7,
        };

        let payload = status_payload(DaemonStatusSnapshot {
            version: "0.3.0".into(),
            tiling_enabled: true,
            effective_tiling_enabled: false,
            pause_reason: Some(spool_domain::PauseReason::StageManager),
            tiled_count: 3,
            floating_count: 1,
            focused_window_id: Some(spool_domain::WindowId(42)),
            focus_display_id: Some(spool_domain::DisplayId("left".into())),
            engine_loop,
            hotkey_tap: hotkey_tap_report(false),
        });

        assert_eq!(
            payload["engineLoop"],
            json!({
                "targetHz": 60,
                "actualHz": 59.5,
                "completedLoops": 120,
                "overrunLoops": 3,
                "lastFrameMilliseconds": 12.5,
                "maxFrameMilliseconds": 31.25,
                "maxFrameMillisecondsScope": "daemonLifetime",
                "dirtyReasonCounts": {
                    "windowAppeared": 2,
                    "windowVanished": 1,
                },
                "completedReconciles": 7,
            })
        );
        assert_eq!(payload["tilingEnabled"], true);
        assert_eq!(payload["effectiveTilingEnabled"], false);
        assert_eq!(payload["pauseReason"], "stageManager");
        assert_eq!(payload["focusDisplayID"], "left");
    }

    #[test]
    fn status_payload_exposes_the_daemon_side_hotkey_tap_state() {
        let engine_loop = EngineLoopStatus {
            target_hz: 60,
            actual_hz: 0.0,
            completed_loops: 0,
            overrun_loops: 0,
            last_frame_milliseconds: 0.0,
            max_frame_milliseconds: 0.0,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: Default::default(),
            completed_reconciles: 0,
        };
        let snapshot_for = |tap_created| DaemonStatusSnapshot {
            version: "0.3.0".into(),
            tiling_enabled: true,
            effective_tiling_enabled: true,
            pause_reason: None,
            tiled_count: 0,
            floating_count: 0,
            focused_window_id: None,
            focus_display_id: None,
            engine_loop: engine_loop.clone(),
            hotkey_tap: hotkey_tap_report(tap_created),
        };

        let degraded = status_payload(snapshot_for(false));
        assert_eq!(degraded["hotkeyTapCreated"], false);
        assert_eq!(degraded["hotkeyLocalMonitorActive"], true);
        assert_eq!(
            degraded["hotkeyTapError"],
            json!("CGEventTap creation failed")
        );

        let healthy = status_payload(snapshot_for(true));
        assert_eq!(healthy["hotkeyTapCreated"], true);
        assert_eq!(healthy["hotkeyLocalMonitorActive"], false);
        assert_eq!(healthy["hotkeyTapError"], serde_json::Value::Null);
    }

    #[test]
    fn the_hotkey_tap_retry_is_immediate_then_throttled_and_never_for_a_created_tap() {
        let now = Instant::now();
        let mut retry = HotkeyTapRetry::new();

        let degraded = hotkey_tap_report(false);
        assert!(retry.due(&degraded, now));
        assert!(
            !retry.due(
                &degraded,
                now + HOTKEY_TAP_RETRY_INTERVAL - Duration::from_millis(1)
            ),
            "within the interval no further attempt is due"
        );
        assert!(retry.due(&degraded, now + HOTKEY_TAP_RETRY_INTERVAL));

        let healthy = hotkey_tap_report(true);
        assert!(!retry.due(&healthy, now), "a created tap is never retried");
    }

    #[test]
    fn unknown_method_is_classified_before_the_busy_gate() {
        assert_eq!(rpc_admission(None, true, None), RpcAdmission::Unknown);
    }

    #[test]
    fn stage_manager_paused_rpc_admission_rejects_layout_but_allows_status_toggle_and_quit() {
        let reason = Some(spool_domain::PauseReason::StageManager);
        for method in [
            RPCMethod::Reconcile,
            RPCMethod::Maximize,
            RPCMethod::Focus,
            RPCMethod::Swap,
            RPCMethod::Layout,
            RPCMethod::Rescue,
            RPCMethod::MoveWindow,
            RPCMethod::FloatingMove,
            RPCMethod::ResizeWindow,
            RPCMethod::ToggleFloating,
            RPCMethod::SwitchSpace,
            RPCMethod::MoveContainerToSpace,
            RPCMethod::FocusDisplay,
            RPCMethod::MoveContainerToDisplay,
            RPCMethod::RulesUndo,
        ] {
            assert_eq!(
                rpc_admission(Some(method), false, reason),
                RpcAdmission::Paused(spool_domain::PauseReason::StageManager),
                "{method:?}"
            );
        }
        for method in [
            RPCMethod::Status,
            RPCMethod::Toggle,
            RPCMethod::Tree,
            RPCMethod::Dump,
            RPCMethod::RulesExplain,
            RPCMethod::Quit,
        ] {
            assert_eq!(
                rpc_admission(Some(method), false, reason),
                RpcAdmission::Handle
            );
        }
    }

    #[test]
    fn swap_outcome_payload_reports_success_rejection_and_no_neighbour_truthfully() {
        assert_eq!(
            super::swap_outcome_payload(spool_domain::ContainerSwapOutcome::Swapped {
                container_a: spool_domain::NodeId(11),
                container_b: spool_domain::NodeId(12),
            }),
            json!({
                "status": "swapped",
                "containerA": "t:11",
                "containerB": "t:12",
            })
        );
        assert_eq!(
            super::swap_outcome_payload(spool_domain::ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::OverlappingSubtrees,
            )),
            json!({"outcome": "overlappingSubtrees"})
        );
        assert_eq!(
            super::swap_outcome_payload(spool_domain::ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::NoNeighbour,
            )),
            json!({"outcome": "noNeighbour"})
        );
    }

    #[test]
    fn space_and_display_parameter_names_are_distinct_and_validated() {
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([("direction".into(), "next".into())])),
                false
            ),
            Some(spool_domain::SpaceTarget::Step(
                spool_domain::SpaceStep::Next
            ))
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([("spaceId".into(), "368".into())])),
                false
            ),
            Some(spool_domain::SpaceTarget::Id(spool_domain::SpaceId(368)))
        );
        assert_eq!(
            parse_space_target(Some(&HashMap::from([("index".into(), "2".into())])), false),
            Some(spool_domain::SpaceTarget::Index(2))
        );
        for invalid_index in ["0", "two", "-1", ""] {
            assert_eq!(
                parse_space_target(
                    Some(&HashMap::from([("index".into(), invalid_index.into())])),
                    false
                ),
                None,
                "index {invalid_index:?}"
            );
        }
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("index".into(), "2".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("index".into(), "2".into()),
                    ("direction".into(), "next".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("direction".into(), "next".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("direction".into(), "next".into()),
                    ("displayId".into(), "display-uuid".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([("direction".into(), "right".into())])),
                false
            ),
            Some(spool_domain::DisplayTarget::Direction(
                spool_domain::FocusDirection::Right
            ))
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([(
                    "displayId".into(),
                    "display-uuid".into()
                )])),
                false
            ),
            Some(spool_domain::DisplayTarget::Id(spool_domain::DisplayId(
                "display-uuid".into()
            )))
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([("displayId".into(), String::new())])),
                false
            ),
            None
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([
                    ("direction".into(), "right".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
    }

    #[test]
    fn swap_parameters_require_one_unambiguous_form() {
        assert_eq!(
            super::parse_swap_request(Some(&HashMap::from([("direction".into(), "left".into())]))),
            Some(super::SwapRequest::Direction(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            super::parse_swap_request(Some(&HashMap::from([
                ("direction".into(), "left".into()),
                ("scope".into(), "window".into()),
            ]))),
            Some(super::SwapRequest::WindowDirection(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            super::parse_swap_request(Some(&HashMap::from([
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into())
            ]))),
            Some(super::SwapRequest::Containers(
                spool_domain::ContainerId::tiling(spool_domain::NodeId(1)),
                spool_domain::ContainerId::tiling(spool_domain::NodeId(2)),
            ))
        );
        for mixed in [
            HashMap::from([
                ("direction".into(), "left".into()),
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into()),
            ]),
            HashMap::from([
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into()),
                ("extra".into(), "value".into()),
            ]),
            HashMap::from([("containerA".into(), "t:1".into())]),
        ] {
            assert_eq!(super::parse_swap_request(Some(&mixed)), None);
        }
    }

    #[test]
    fn directional_hotkey_router_request_reaches_the_directional_parser() {
        let binding = spool_domain::KeyBinding {
            chord: spool_domain::KeyChord::parse("alt+shift+h").unwrap(),
            command: spool_domain::HotkeyCommand::Swap(spool_domain::FocusDirection::Left),
        };
        let request = crate::hotkey_router::request_for_binding(binding, "hotkey");
        assert_eq!(request.typed_method(), Some(RPCMethod::Layout));
        assert_eq!(
            super::parse_layout_request(request.params.as_ref()),
            Some(super::LayoutRequest::DirectionalHotkey(
                spool_domain::FocusDirection::Left
            ))
        );
    }

    #[test]
    fn layout_parameters_are_typed_swap_or_insert_requests() {
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), "left".into()),
            ]))),
            Some(super::LayoutRequest::Swap(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([
                (
                    "operation".into(),
                    super::DIRECTIONAL_HOTKEY_OPERATION.into()
                ),
                ("direction".into(), "left".into()),
            ]))),
            Some(super::LayoutRequest::DirectionalHotkey(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "42".into()),
                ("slot".into(), "3".into()),
            ]))),
            Some(super::LayoutRequest::InsertWindow {
                window_id: spool_domain::WindowId(42),
                slot: 3,
            })
        );
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "last".into()),
            ]))),
            Some(super::LayoutRequest::InsertFocused(
                spool_domain::ChainEdge::Last
            ))
        );
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "1".into()),
                ("ratio".into(), "0.4".into()),
            ]))),
            Some(super::LayoutRequest::ProfileSet {
                slot: 1,
                ratio: 0.4,
            })
        );
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([(
                "operation".into(),
                "reset".into(),
            )]))),
            Some(super::LayoutRequest::ProfileReset)
        );
        for (operation, action) in [
            ("ratioCycle", spool_domain::LayoutRatioAction::Cycle),
            ("ratioGrow", spool_domain::LayoutRatioAction::Grow),
            ("ratioShrink", spool_domain::LayoutRatioAction::Shrink),
        ] {
            assert_eq!(
                super::parse_layout_request(Some(&HashMap::from([(
                    "operation".into(),
                    operation.into(),
                )]))),
                Some(super::LayoutRequest::Ratio(action))
            );
            assert_eq!(
                super::parse_layout_request(Some(&HashMap::from([
                    ("operation".into(), operation.into()),
                    ("ratio".into(), "0.5".into()),
                ]))),
                None,
                "ratio operations accept no extra fields"
            );
        }
        assert_eq!(
            super::parse_layout_request(Some(&HashMap::from([(
                "operation".into(),
                "undoReset".into(),
            )]))),
            Some(super::LayoutRequest::ProfileUndoReset)
        );
        for invalid in [
            HashMap::new(),
            HashMap::from([("direction".into(), "left".into())]),
            HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), "diagonal".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "not-a-window".into()),
                ("slot".into(), "3".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "42".into()),
                ("slot".into(), "-1".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "middle".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "0".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "1".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "NaN".into()),
            ]),
        ] {
            assert_eq!(super::parse_layout_request(Some(&invalid)), None);
        }
    }

    #[test]
    fn follow_accepts_only_boolean_strings_and_defaults_to_false() {
        assert_eq!(parse_follow(None), Some(false));
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "true".into())]))),
            Some(true)
        );
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "false".into())]))),
            Some(false)
        );
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "yes".into())]))),
            None
        );
    }

    #[test]
    fn floating_move_params_require_exactly_two_finite_numbers() {
        assert_eq!(
            parse_floating_move(Some(&HashMap::from([
                ("dx".into(), "-24.5".into()),
                ("dy".into(), "0".into()),
            ]))),
            Ok(spool_ipc::FloatingMove { dx: -24.5, dy: 0.0 })
        );
        assert_eq!(
            parse_floating_move(Some(&HashMap::from([
                ("dx".into(), "0".into()),
                ("dy".into(), "0".into()),
            ]))),
            Ok(spool_ipc::FloatingMove { dx: 0.0, dy: 0.0 })
        );
        for invalid in [
            None,
            Some(HashMap::from([("dx".into(), "1".into())])),
            Some(HashMap::from([
                ("dx".into(), "1".into()),
                ("dy".into(), "2".into()),
                ("extra".into(), "3".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "NaN".into()),
                ("dy".into(), "0".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "0".into()),
                ("dy".into(), "inf".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "left".into()),
                ("dy".into(), "0".into()),
            ])),
        ] {
            assert!(parse_floating_move(invalid.as_ref()).is_err());
        }
    }

    #[test]
    fn long_running_rpc_methods_outlive_the_default_main_thread_timeout() {
        assert_eq!(
            rpc_response_timeout(Some(RPCMethod::Status)),
            Duration::from_secs(3)
        );
        for method in [
            RPCMethod::Reconcile,
            RPCMethod::Rescue,
            RPCMethod::SwitchSpace,
            RPCMethod::MoveContainerToSpace,
            RPCMethod::MoveContainerToDisplay,
            RPCMethod::Quit,
        ] {
            assert_eq!(
                rpc_response_timeout(Some(method)),
                Duration::from_secs(30),
                "{method:?}"
            );
        }
    }

    #[test]
    fn floating_geometry_busy_outcomes_match_the_swift_dispatcher() {
        assert_eq!(
            rpc_admission(Some(RPCMethod::Status), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Dump), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::RulesExplain), true, None),
            RpcAdmission::Handle,
            "rules explain is a read and stays available while geometry settles"
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::RulesUndo), true, None),
            RpcAdmission::Busy,
            "rules undo writes Space membership and waits for the settle"
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Reconcile), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::MoveWindow), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::FloatingMove), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::ResizeWindow), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), true, None),
            RpcAdmission::Busy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), false, None),
            RpcAdmission::Handle
        );
    }

    /// A Space switch pumps the main run loop so its own chord can clear the
    /// hotkey tap. That makes the tap callback reachable while the RPC handler
    /// already mutably borrows the engine. Production models that as
    /// `maximize_eligible = None`; the real decision function must consume
    /// rather than panic or leak the press.
    #[test]
    fn hotkey_decisions_consume_every_action_even_when_the_engine_is_engaged() {
        use spool_domain::HotkeyAction;

        // `None` is the engaged-engine value the callback produces on
        // `try_borrow` failure.
        assert!(
            super::hotkey_consume_decision(HotkeyAction::Maximize, None),
            "an engaged engine must still consume Maximize, not leak it"
        );
        assert!(
            super::hotkey_consume_decision(HotkeyAction::SwitchSpace, None),
            "every non-Maximize action consumes regardless of the engine"
        );
        // A reachable engine still narrows Maximize to its eligibility.
        assert!(super::hotkey_consume_decision(
            HotkeyAction::Maximize,
            Some(true)
        ));
        assert!(!super::hotkey_consume_decision(
            HotkeyAction::Maximize,
            Some(false)
        ));
    }
}
