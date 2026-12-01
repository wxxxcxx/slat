use spool_ipc::{RPCMethod, RPCRequest, RpcClient};
use std::path::PathBuf;
use std::time::Duration;

pub(crate) fn requests_help(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
}

pub(crate) fn call_outcome(
    method: RPCMethod,
    params: std::collections::HashMap<String, String>,
    kind: &str,
    target: &str,
) -> i32 {
    let mut request = request(method);
    request.params = Some(params);
    let response = match RpcClient::new(socket_path()).call(request, Duration::from_secs(5)) {
        Ok(response) => response,
        Err(_) => {
            println!(
                "❌ Could not connect to Spool daemon via Local IPC socket. Is 'spool run' running?"
            );
            return 1;
        }
    };
    if !response.success {
        println!(
            "❌ Failed: {}",
            response.error.unwrap_or_else(|| "Unknown error".into())
        );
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

pub(crate) fn swift_style_io_error(error: &std::io::Error) -> String {
    let Some(code) = error.raw_os_error() else {
        return error.to_string();
    };
    let rendered = error.to_string();
    let message = rendered
        .split(" (os error ")
        .next()
        .unwrap_or("Unknown error");
    format!("Error Domain=NSPOSIXErrorDomain Code={code} \"{message}\"")
}

pub(crate) fn request(method: RPCMethod) -> RPCRequest {
    RPCRequest::with_method(format!("cli-{}", std::process::id()), method)
}

pub(crate) fn socket_path() -> PathBuf {
    std::env::var_os("SPOOL_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/spool.sock"))
}
