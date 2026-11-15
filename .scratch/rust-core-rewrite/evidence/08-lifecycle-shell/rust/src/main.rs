//! PROTOPTYPE ONLY: a Rust lifecycle shell with AppKit, UDS IPC, status and quit.
//! It intentionally has no container tree, AX access, overlays, or window writes.
#![allow(non_snake_case)]

mod protocol;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use protocol::{RPCMethod, RPCRequest, RPCResponse};
use serde_json::{Value, json};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const SCHEMA: &str = "lifecycle-shell-v1";
const VERSION: &str = "0.0.0-lifecycle-prototype";
static STATUS_CALLS: AtomicU64 = AtomicU64::new(0);
static QUIT_CALLS: AtomicU64 = AtomicU64::new(0);

struct InstanceLock {
    fd: i32,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if self.fd >= 0 {
            unsafe { libc::flock(self.fd, libc::LOCK_UN) };
            unsafe { libc::close(self.fd) };
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let command = args.get(1).map(String::as_str).unwrap_or("run");
    let result = match command {
        "run" => run_daemon(),
        "status" => cli_call("status", 3),
        "quit" => cli_call("quit", 30),
        "slow" => run_slow_server(),
        _ => {
            eprintln!("usage: spool [run|status|quit|slow]");
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn socket_path() -> PathBuf {
    PathBuf::from(env::var("SPOOL_PROTO_SOCKET").unwrap_or_else(|_| "/tmp/spool.sock".into()))
}

fn log_path() -> PathBuf {
    PathBuf::from(env::var("SPOOL_PROTO_LOG").unwrap_or_else(|_| "/tmp/spool-lifecycle-prototype.log".into()))
}

fn log_event(stage: &str, fields: Value) {
    let entry = json!({
        "ts": format!("{:.6}", unix_time()),
        "schema": SCHEMA,
        "version": VERSION,
        "pid": std::process::id(),
        "stage": stage,
        "fields": fields,
    });
    let line = entry.to_string();
    eprintln!("{line}");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(file, "{line}");
    }
}

fn unix_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn acquire_instance_lock(path: &Path) -> Result<InstanceLock, String> {
    let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| "lock path contains NUL".to_string())?;
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_CREAT | libc::O_RDWR, 0o600) };
    if fd < 0 {
        return Err(format!("open instance lock failed: {}", std::io::Error::last_os_error()));
    }
    if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(format!("instance lock busy: {error}"));
    }
    Ok(InstanceLock { fd })
}

fn socket_is_live(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

fn run_daemon() -> Result<(), String> {
    log_event("start", json!({ "socket": socket_path(), "log": log_path() }));
    let socket = socket_path();
    let lock_path = PathBuf::from(format!("{}.lock", socket.display()));
    let _lock = acquire_instance_lock(&lock_path).map_err(|error| {
        log_event("duplicate_rejected", json!({ "reason": error }));
        error
    })?;

    if socket_is_live(&socket) {
        log_event("duplicate_rejected", json!({ "reason": "socket_live", "socket": socket }));
        return Err("another daemon is already listening on the socket".into());
    }
    if socket.exists() {
        fs::remove_file(&socket).map_err(|error| format!("remove stale socket: {error}"))?;
        log_event("stale_socket_removed", json!({ "socket": socket }));
    }

    let mtm = MainThreadMarker::new().ok_or("daemon must start on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    let policy_ok = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    log_event("appkit_ready", json!({ "accessory": policy_ok }));

    let listener = UnixListener::bind(&socket).map_err(|error| format!("bind socket: {error}"))?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("chmod socket: {error}"))?;
    log_event("ipc_ready", json!({ "socket": socket }));

    thread::spawn(move || accept_loop(listener));
    log_event("run_loop_enter", json!({ "status_calls": 0, "quit_calls": 0 }));
    app.run();

    let _ = fs::remove_file(&socket);
    log_event("stopped", json!({
        "status_calls": STATUS_CALLS.load(Ordering::SeqCst),
        "quit_calls": QUIT_CALLS.load(Ordering::SeqCst)
    }));
    Ok(())
}


fn run_slow_server() -> Result<(), String> {
    let socket = socket_path();
    let lock_path = PathBuf::from(format!("{}.lock", socket.display()));
    let _lock = acquire_instance_lock(&lock_path)?;
    if socket_is_live(&socket) { return Err("another daemon is already listening on the slow socket".into()); }
    if socket.exists() { fs::remove_file(&socket).map_err(|e| format!("remove slow socket: {e}"))?; }
    let listener = UnixListener::bind(&socket).map_err(|e| format!("bind slow socket: {e}"))?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    log_event("slow_ready", json!({ "socket": socket }));
    for incoming in listener.incoming() {
        let mut stream = incoming.map_err(|e| format!("accept slow client: {e}"))?;
        thread::spawn(move || {
            let started = Instant::now();
            let mut buffer = [0u8; 8192];
            let count = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..count]).to_string();
            log_event("slow_request_received", json!({ "request": request, "bytes": count }));
            thread::sleep(Duration::from_secs(6));
            let _ = stream.write_all(b"{\"id\":\"late\",\"success\":true}");
            log_event("slow_response_attempted", json!({ "elapsed_ms": started.elapsed().as_millis() }));
        });
    }
    Ok(())
}

fn accept_loop(listener: UnixListener) {
    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                handle_client(&mut stream);
            }
            Err(error) => {
                log_event("accept_error", json!({ "error": error.to_string() }));
                break;
            }
        }
    }
}

fn handle_client(stream: &mut UnixStream) {
    let started = Instant::now();
    let mut buffer = [0u8; 8192];
    let count = match stream.read(&mut buffer) {
        Ok(0) | Err(_) => return,
        Ok(count) => count,
    };
    let request: RPCRequest = match serde_json::from_slice(&buffer[..count]) {
        Ok(request) => request,
        Err(error) => {
            log_event("rpc_invalid", json!({ "error": error.to_string(), "elapsed_ms": started.elapsed().as_millis() }));
            let response = RPCResponse {
                id: "unknown".into(),
                success: false,
                data: None,
                error: Some("Invalid JSON-RPC request payload".into()),
            };
            let _ = write_response(stream, &response);
            return;
        }
    };
    log_event("rpc_received", json!({ "id": request.id, "method": request.method }));
    let (response, stop_after) = dispatch(&request);
    let _ = write_response(stream, &response);
    log_event("rpc_answered", json!({
        "id": request.id,
        "method": request.method,
        "success": response.success,
        "elapsed_ms": started.elapsed().as_millis(),
    }));
    if stop_after {
        let socket = socket_path();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            let _ = fs::remove_file(&socket);
            log_event("stopped", json!({
                "status_calls": STATUS_CALLS.load(Ordering::SeqCst),
                "quit_calls": QUIT_CALLS.load(Ordering::SeqCst),
                "reason": "quit_rpc"
            }));
            std::process::exit(0);
        });
    }
}

fn dispatch(request: &RPCRequest) -> (RPCResponse, bool) {
    match RPCMethod::Status {
        _ => {}
    }
    let method = match request.method.as_str() {
        "status" => Some(RPCMethod::Status),
        "quit" => Some(RPCMethod::Quit),
        _ => None,
    };
    match method {
        Some(RPCMethod::Status) => {
            STATUS_CALLS.fetch_add(1, Ordering::SeqCst);
            let data = json!({
                "daemon": "running",
                "version": VERSION,
                "tilingEnabled": false,
                "managedWindows": "0",
                "tiledWindows": "0",
                "floatingWindows": "0",
                "focusedWindowID": "none",
            });
            (RPCResponse { id: request.id.clone(), success: true, data: Some(data), error: None }, false)
        }
        Some(RPCMethod::Quit) => {
            QUIT_CALLS.fetch_add(1, Ordering::SeqCst);
            let data = json!({ "status": "shutting_down", "unrestored": 0 });
            (RPCResponse { id: request.id.clone(), success: true, data: Some(data), error: None }, true)
        }
        None => {
            let error = format!("Unknown RPC method '{}'", request.method);
            (RPCResponse { id: request.id.clone(), success: false, data: None, error: Some(error) }, false)
        }
    }
}

fn write_response(stream: &mut UnixStream, response: &RPCResponse) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(response).map_err(std::io::Error::other)?;
    stream.write_all(&bytes)?;
    stream.flush()
}

fn cli_call(method: &str, timeout_seconds: u64) -> Result<(), String> {
    let socket = socket_path();
    let mut stream = UnixStream::connect(&socket).map_err(|error| format!("connect {}: {error}", socket.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout_seconds))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(timeout_seconds))).map_err(|e| e.to_string())?;
    let request = RPCRequest { id: "prototype-cli".into(), method: method.into(), params: None };
    let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    stream.write_all(&bytes).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                data.extend_from_slice(&buffer[..count]);
                if serde_json::from_slice::<RPCResponse>(&data).is_ok() { break; }
            }
            Err(error) => return Err(format!("read response: {error}")),
        }
    }
    let response: RPCResponse = serde_json::from_slice(&data).map_err(|e| format!("decode response: {e}; raw={}", String::from_utf8_lossy(&data)))?;
    println!("{}", serde_json::to_string_pretty(&response).map_err(|e| e.to_string())?);
    if response.success { Ok(()) } else { Err(response.error.unwrap_or_else(|| "RPC failed".into())) }
}
