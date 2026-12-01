use super::logging::log_event;
use crate::engine_loop::{MainThreadCall, MainThreadInput};
use crate::rpc::rpc_response_timeout;
use serde_json::json;
use spool_ipc::{RPCMethod, RPCResponse, ReceiveOutcome, RpcServer};
use std::path::PathBuf;
use std::sync::mpsc;
#[cfg(debug_assertions)]
use std::thread;
#[cfg(debug_assertions)]
use std::time::Duration;

pub(crate) fn accept_loop(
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
