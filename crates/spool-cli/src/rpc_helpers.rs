use spool_ipc::{RPCMethod, RPCRequest, RpcClient};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The one diagnostic every daemon-backed command prints when the daemon is
/// not reachable: it names the socket the CLI tried and how to start a daemon.
pub(crate) fn daemon_unreachable(socket: &Path) -> String {
    format!(
        "❌ Could not reach the Spool daemon at {}. Start it with `spool run`.",
        socket.display()
    )
}

/// The one invocation shell for every `action`/`daemon` command: it calls the
/// daemon and, when the call fails, prints the shared diagnostic on stderr and
/// yields exit 1. The diagnostic goes to stderr because it is a failure, while
/// clap routes usage errors there too.
pub(crate) fn call_daemon(
    request: RPCRequest,
    timeout: Duration,
) -> Result<spool_ipc::RPCResponse, i32> {
    call_daemon_at(&socket_path(), request, timeout)
}

/// The same shell for a caller that resolved its own socket path (rule actions
/// take the socket as a parameter so their unit tests can bind one).
pub(crate) fn call_daemon_at(
    socket: &Path,
    request: RPCRequest,
    timeout: Duration,
) -> Result<spool_ipc::RPCResponse, i32> {
    RpcClient::new(socket).call(request, timeout).map_err(|_| {
        eprintln!("{}", daemon_unreachable(socket));
        1
    })
}

/// What every command prints when the daemon answered but refused the work.
pub(crate) fn failed_line(response: &spool_ipc::RPCResponse) {
    println!(
        "❌ Failed: {}",
        response
            .error
            .clone()
            .unwrap_or_else(|| "Unknown error".into())
    );
}

pub(crate) fn call_outcome(
    method: RPCMethod,
    params: std::collections::HashMap<String, String>,
    kind: &str,
    target: &str,
) -> i32 {
    let mut request = request(method);
    request.params = Some(params);
    let Ok(response) = call_daemon(request, Duration::from_secs(5)) else {
        return 1;
    };
    if !response.success {
        failed_line(&response);
        return 1;
    }
    let outcome = response
        .data
        .as_ref()
        .and_then(|data| data.get("outcome"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("failed");
    match outcome {
        "moved" | "switched" | "focused" => {
            println!("✅ {kind} {target}: {outcome}");
            0
        }
        "noop" => {
            println!("↔️  {kind} {target}: no change");
            0
        }
        "noNeighbour" | "noFocusedContainer" => {
            println!("↔️  {kind} {target}: {outcome}");
            0
        }
        other => {
            println!("❌ {kind} {target}: {other}");
            1
        }
    }
}

/// Send one outcome-returning method to an explicit socket and return its
/// `data.outcome` string, or the shared failure exit code.
pub(crate) fn call_outcome_string_at(method: RPCMethod, socket: &Path) -> Result<String, i32> {
    let Ok(response) = call_daemon_at(socket, request(method), Duration::from_secs(3)) else {
        return Err(1);
    };
    if !response.success {
        failed_line(&response);
        return Err(1);
    }
    Ok(response
        .data
        .as_ref()
        .and_then(|data| data.get("outcome"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
        .to_string())
}

pub(crate) fn request(method: RPCMethod) -> RPCRequest {
    RPCRequest::with_method(format!("cli-{}", std::process::id()), method)
}

pub(crate) fn socket_path() -> PathBuf {
    std::env::var_os("SPOOL_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/spool.sock"))
}
