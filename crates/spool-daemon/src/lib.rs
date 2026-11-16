//! Spool daemon lifecycle and main-thread orchestration.

#![forbid(unsafe_code)]

mod rpc_pump;

use rpc_pump::MainThreadCall;
use serde_json::{Value, json};
use spool_config::{load_startup, user_config_path};
use spool_ipc::{RPCRequest, RPCResponse, ReceiveOutcome, RpcServer};
use spool_platform::{InstanceLock, run_appkit_accessory};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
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

        let (call_tx, call_rx) = mpsc::channel();
        rpc_pump::start(call_rx, {
            let log_path = run_config.log_path.clone();
            let version = run_config.version.clone();
            move |request| {
                log_event(
                    &log_path,
                    &version,
                    "rpc_received",
                    json!({"id": request.id, "method": request.method}),
                );
                dispatch_value(&request, &version)
            }
        });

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
        Ok(())
    })
}

fn accept_loop(
    server: RpcServer,
    call_tx: mpsc::Sender<MainThreadCall>,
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
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        if call_tx
            .send(MainThreadCall {
                request,
                response: response_tx,
            })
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
        if let Err(error) = connection.respond(&response) {
            log_event(
                &log_path,
                &version,
                "response_write_failed",
                json!({"id": request_id, "method": method, "error": error.to_string()}),
            );
            continue;
        }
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

        if method == "quit" {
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

fn dispatch_value(request: &RPCRequest, version: &str) -> RPCResponse {
    match request.method.as_str() {
        "status" => RPCResponse::success(
            request.id.clone(),
            json!({
                "daemon": "running",
                "version": version,
                "tilingEnabled": false,
                "managedWindows": "0",
                "tiledWindows": "0",
                "floatingWindows": "0",
                "focusedWindowID": "none",
            }),
        ),
        "quit" => RPCResponse::success(
            request.id.clone(),
            json!({"status": "shutting_down", "unrestored": 0}),
        ),
        method => {
            RPCResponse::failure(request.id.clone(), format!("Unknown RPC method '{method}'"))
        }
    }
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
        "version": version,
        "pid": std::process::id(),
        "stage": stage,
        "fields": fields,
    });
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(file, "{entry}");
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
