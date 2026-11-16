//! Spool daemon lifecycle and main-thread orchestration.

#![forbid(unsafe_code)]

mod debug_seam;
mod engine_host;
mod hotkey_router;
mod rpc_pump;
mod snapshot_worker;
mod standin_host;

use debug_seam::e2e_empty_desktop;
use engine_host::{EngineHost, EngineHostDependencies, EngineUiPorts, FileDiagnostics};
use hotkey_router::request_for_action;
use rpc_pump::{MainThreadCall, MainThreadInput};
use serde_json::{Value, json};
use snapshot_worker::ThreadedSnapshotWorker;
use spool_config::{load_startup, user_config_path};
use spool_domain::{
    HotkeyAction, PointerEventObserving, StandInPresentationSpec, SystemEventObserving,
    WindowObserving,
};
use spool_ipc::{RPC_SCHEMA, RPCMethod, RPCRequest, RPCResponse, ReceiveOutcome, RpcServer};
use spool_platform::{
    GlobalHotkeyManager, InstanceLock, SystemCapture, SystemDesktop, SystemEventSources,
    SystemFocusBackdrop, SystemInteraction, SystemPointerInput, SystemStandInPresenter,
    SystemWindowObserver, SystemWindowWriter, install_exit_signal_sources, run_appkit_accessory,
};
use standin_host::ManagedStandIns;
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "lifecycle-shell-v1";
const MAIN_THREAD_RPC_TIMEOUT: Duration = Duration::from_secs(3);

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
    let config_path = std::env::var_os("SPOOL_CONFIG_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(user_config_path);
    let layout_config: spool_domain::LayoutConfig = load_startup(&config_path);
    log_event(
        &config.log_path,
        &config.version,
        "start",
        json!({
            "socket": config.socket_path,
            "log": config.log_path,
            "config": config_path,
            "configGap": layout_config.gap,
            "keyBindings": layout_config.key_bindings.len(),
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
        pointer.set_on_pointer_event(Some(Box::new(move |event| {
            let _ = pointer_tx.send(MainThreadInput::Pointer(event));
        })));
        let focus_backdrop =
            SystemFocusBackdrop::new(spool_domain::FocusBackdropPresentationSpec::default())
                .map_err(|error| {
                    log_event(
                        &run_config.log_path,
                        &run_config.version,
                        "focus_backdrop_failed",
                        json!({"error": error}),
                    );
                    format!("create focus backdrop: {error}")
                })?;
        let interaction = SystemInteraction::new(
            spool_domain::InteractionPresentationSpec::default(),
        )
        .map_err(|error| {
            log_event(
                &run_config.log_path,
                &run_config.version,
                "interaction_overlay_failed",
                json!({"error": error}),
            );
            format!("create interaction overlays: {error}")
        })?;

        let presenter =
            SystemStandInPresenter::new(SystemDesktop::new(), StandInPresentationSpec::default())?;
        let snapshots = ThreadedSnapshotWorker::new(
            engine_config.snapshot_refresh_interval_ms,
            SystemDesktop::new(),
            SystemWindowWriter::new(),
            SystemCapture::new(),
            FileDiagnostics::new(
                run_config.log_path.clone(),
                spool_domain::DiagnosticCategory::Capture,
            ),
        );
        let standins = ManagedStandIns::new(Box::new(presenter), Box::new(snapshots));
        let hotkey_bindings = engine_config.key_bindings.clone();
        let mut engine = EngineHost::new(
            engine_config,
            EngineHostDependencies {
                desktop: SystemDesktop::new(),
                writer: SystemWindowWriter::new(),
                diagnostics: FileDiagnostics::new(
                    run_config.log_path.clone(),
                    spool_domain::DiagnosticCategory::Engine,
                ),
                desktop_diagnostics: FileDiagnostics::new(
                    run_config.log_path.clone(),
                    spool_domain::DiagnosticCategory::Desktop,
                ),
                observer: Box::new(observer),
                events: Box::new(events),
                pointer: Box::new(pointer),
                ui: EngineUiPorts::new(
                    Box::new(standins),
                    Box::new(focus_backdrop),
                    Box::new(interaction),
                ),
            },
        );
        #[cfg(debug_assertions)]
        if e2e_empty_desktop() || e2e_focus_tree() || e2e_floating_tree() {
            engine.disable_desktop_io_for_e2e();
        }
        if let Some(window_ids) = restore_probe_window_ids() {
            engine.seed_restore_probe_windows(&window_ids);
        } else if e2e_focus_tree() {
            engine.seed_focus_tree_for_e2e();
        } else if e2e_floating_tree() {
            engine.set_e2e_geometry_outcomes(e2e_geometry_outcomes());
            engine.seed_floating_tree_for_e2e();
        } else if !e2e_empty_desktop() {
            engine.start();
        }

        let hotkeys = Rc::new(RefCell::new(GlobalHotkeyManager::new(hotkey_bindings, {
            let hotkey_tx = call_tx.clone();
            move |action| {
                let _ = hotkey_tx.send(MainThreadInput::Hotkey(action));
            }
        })));
        let hotkeys_for_pump = Rc::clone(&hotkeys);
        rpc_pump::start(call_rx, call_tx.clone(), {
            let log_path = run_config.log_path.clone();
            let version = run_config.version.clone();
            let signal_socket_path = run_config.socket_path.clone();
            let hotkeys = hotkeys_for_pump;
            let mut hotkey_sequence = 0_u64;
            move |input| match input {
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
                    let response = dispatch_value(&call.request, &version, &mut engine);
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
                    let request = request_for_action(action, format!("hotkey-{hotkey_sequence}"));
                    let method = request.method.clone();
                    log_event(
                        &log_path,
                        &version,
                        "hotkey_action",
                        json!({"action": action.as_str(), "method": method}),
                    );
                    if action == HotkeyAction::Quit {
                        hotkeys.borrow_mut().stop();
                        log_event(
                            &log_path,
                            &version,
                            "shutdown_restore_started",
                            json!({"reason": "hotkey_quit"}),
                        );
                    }
                    let response = dispatch_value(&request, &version, &mut engine);
                    log_event(
                        &log_path,
                        &version,
                        "hotkey_action_result",
                        json!({
                            "action": action.as_str(),
                            "method": method,
                            "success": response.success,
                            "error": response.error,
                            "data": response.data,
                        }),
                    );
                    if action == HotkeyAction::Quit {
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
                MainThreadInput::WindowFact(change) => engine.on_window_fact(change),
                MainThreadInput::SystemEvent(event) => engine.on_system_event(event),
                MainThreadInput::Pointer(event) => engine.on_pointer_event(event),
                MainThreadInput::ExitSignal(signal) => {
                    hotkeys.borrow_mut().stop();
                    log_event(
                        &log_path,
                        &version,
                        "shutdown_restore_started",
                        json!({"reason": "signal", "signal": signal}),
                    );
                    let report = engine.shutdown();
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
                MainThreadInput::Tick => engine.on_tick(),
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
        let is_quit = request.typed_method() == Some(RPCMethod::Quit);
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

        let response = match response_rx.recv_timeout(MAIN_THREAD_RPC_TIMEOUT) {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RpcAdmission {
    Handle,
    Busy,
    GeometryBusy,
    Unknown,
}

fn rpc_admission(method: Option<RPCMethod>, settling: bool) -> RpcAdmission {
    let Some(method) = method else {
        return RpcAdmission::Unknown;
    };
    if !settling || matches!(method, RPCMethod::Status | RPCMethod::Reconcile) {
        return RpcAdmission::Handle;
    }
    if matches!(method, RPCMethod::MoveWindow | RPCMethod::ResizeWindow) {
        return RpcAdmission::GeometryBusy;
    }
    RpcAdmission::Busy
}

fn dispatch_value(
    request: &RPCRequest,
    version: &str,
    engine: &mut EngineHost<
        spool_platform::SystemDesktop,
        spool_platform::SystemWindowWriter,
        FileDiagnostics,
    >,
) -> RPCResponse {
    let Some(method) = request.typed_method() else {
        return RPCResponse::failure(
            request.id.clone(),
            format!("Unknown RPC method '{}'", request.method),
        );
    };
    match rpc_admission(Some(method), engine.is_floating_geometry_settling()) {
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
        RpcAdmission::Handle => {}
    }
    match method {
        RPCMethod::Status => {
            let tiled_count = engine.tiled_window_count();
            let floating_count = engine.floating_window_count();
            RPCResponse::success(
                request.id.clone(),
                json!({
                    "daemon": "running",
                    "version": version,
                    "schema": RPC_SCHEMA,
                    "tilingEnabled": engine.is_enabled(),
                    "managedWindows": (tiled_count + floating_count).to_string(),
                    "tiledWindows": tiled_count.to_string(),
                    "floatingWindows": engine.floating_window_count().to_string(),
                    "focusedWindowID": engine
                        .focused_window_id()
                        .map(|window_id| window_id.0.to_string())
                        .unwrap_or_else(|| "none".into()),
                }),
            )
        }
        RPCMethod::Reconcile => {
            #[cfg(debug_assertions)]
            if std::env::var_os("SPOOL_E2E_QUEUE_RECONCILE").is_some() {
                engine.set_gate(spool_domain::ReconcileGate::Dragging, false);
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
        RPCMethod::Toggle => match engine.execute(spool_domain::EngineCommand::Toggle) {
            spool_domain::EngineCommandResult::Toggled { tiling_enabled } => {
                RPCResponse::success(request.id.clone(), json!({"tiling": tiling_enabled}))
            }
            _ => RPCResponse::failure(
                request.id.clone(),
                "Toggle command returned a non-toggle result",
            ),
        },
        RPCMethod::Layout => {
            let params = request.params.as_ref();
            let Some(raw_orientation) = params.and_then(|params| params.get("orientation")) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    "Missing 'orientation' parameter. Expected 'horizontal' or 'vertical'",
                );
            };
            let Some(orientation) = spool_domain::SplitOrientation::parse(raw_orientation) else {
                return RPCResponse::failure(
                    request.id.clone(),
                    format!(
                        "Invalid orientation '{raw_orientation}'. Expected 'horizontal' or 'vertical'"
                    ),
                );
            };
            match engine.execute(spool_domain::EngineCommand::Layout(orientation)) {
                spool_domain::EngineCommandResult::Layout {
                    status,
                    orientation,
                } => RPCResponse::success(
                    request.id.clone(),
                    json!({
                        "status": status.as_str(),
                        "orientation": match orientation {
                            spool_domain::SplitOrientation::Horizontal => "horizontal",
                            spool_domain::SplitOrientation::Vertical => "vertical",
                        },
                    }),
                ),
                _ => RPCResponse::failure(
                    request.id.clone(),
                    "Layout command returned a non-layout result",
                ),
            }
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
            let params = request.params.as_ref();
            if let Some(raw_direction) = params.and_then(|params| params.get("direction")) {
                let Some(direction) = spool_domain::FocusCommand::parse(raw_direction)
                    .and_then(spool_domain::FocusCommand::direction)
                else {
                    return RPCResponse::failure(
                        request.id.clone(),
                        format!("Unknown swap direction '{raw_direction}'"),
                    );
                };
                return match engine.execute(spool_domain::EngineCommand::Swap(direction)) {
                    spool_domain::EngineCommandResult::Swapped {
                        windows: Some((window_a, window_b)),
                    } => RPCResponse::success(
                        request.id.clone(),
                        json!({
                            "status": "swapped",
                            "windowA": window_a.0.to_string(),
                            "windowB": window_b.0.to_string(),
                        }),
                    ),
                    spool_domain::EngineCommandResult::Swapped { windows: None } => {
                        RPCResponse::success(request.id.clone(), json!({"outcome": "noNeighbour"}))
                    }
                    _ => RPCResponse::failure(
                        request.id.clone(),
                        "Swap command returned a non-swap result",
                    ),
                };
            }

            if params.is_some_and(|params| {
                params.contains_key("windowA") || params.contains_key("windowB")
            }) {
                let Some(window_a) = params
                    .and_then(|params| params.get("windowA"))
                    .and_then(|value| value.parse::<u32>().ok())
                else {
                    return RPCResponse::failure(
                        request.id.clone(),
                        "Missing or invalid windowA / windowB parameters",
                    );
                };
                let Some(window_b) = params
                    .and_then(|params| params.get("windowB"))
                    .and_then(|value| value.parse::<u32>().ok())
                else {
                    return RPCResponse::failure(
                        request.id.clone(),
                        "Missing or invalid windowA / windowB parameters",
                    );
                };
                return match engine.execute(spool_domain::EngineCommand::SwapWindows {
                    window_a: spool_domain::WindowId(window_a),
                    window_b: spool_domain::WindowId(window_b),
                }) {
                    spool_domain::EngineCommandResult::Swapped { .. } => {
                        RPCResponse::success(request.id.clone(), json!({"status": "swapped"}))
                    }
                    _ => RPCResponse::failure(
                        request.id.clone(),
                        "Swap command returned a non-swap result",
                    ),
                };
            }

            RPCResponse::failure(
                request.id.clone(),
                "Missing parameters. Try 'swap direction:<left|right|up|down>' or 'swap windowA:<id> windowB:<id>'",
            )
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
        RPCMethod::ToggleFloating => match engine
            .execute(spool_domain::EngineCommand::ToggleFloating)
        {
            spool_domain::EngineCommandResult::ToggledFloating { layer } => RPCResponse::success(
                request.id.clone(),
                json!({"layer": layer.map(spool_domain::WindowClass::as_str).unwrap_or("none")}),
            ),
            _ => RPCResponse::failure(
                request.id.clone(),
                "Toggle floating returned a non-layer result",
            ),
        },
        RPCMethod::Quit => {
            let report = engine.shutdown();
            RPCResponse::success(
                request.id.clone(),
                json!({"status": "shutting_down", "unrestored": report.unrestored}),
            )
        }
    }
}

fn restore_probe_window_ids() -> Option<Vec<spool_domain::WindowId>> {
    #[cfg(debug_assertions)]
    {
        let raw = std::env::var("SPOOL_SYSTEM_PROBE_WINDOW_IDS").ok()?;
        let window_ids = raw
            .split(',')
            .filter_map(|value| value.trim().parse::<u32>().ok())
            .map(spool_domain::WindowId)
            .collect::<Vec<_>>();
        (!window_ids.is_empty()).then_some(window_ids)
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
    use super::{RpcAdmission, rpc_admission};
    use spool_ipc::RPCMethod;

    #[test]
    fn unknown_method_is_classified_before_the_busy_gate() {
        assert_eq!(rpc_admission(None, true), RpcAdmission::Unknown);
    }

    #[test]
    fn floating_geometry_busy_outcomes_match_the_swift_dispatcher() {
        assert_eq!(
            rpc_admission(Some(RPCMethod::Status), true),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Reconcile), true),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::MoveWindow), true),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::ResizeWindow), true),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), true),
            RpcAdmission::Busy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), false),
            RpcAdmission::Handle
        );
    }
}
