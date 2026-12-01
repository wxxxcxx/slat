#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]
use spool_ipc::{AfterResponse, RPCRequest, RPCResponse, RpcClient, RpcServer};
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::Duration;

fn temp_socket(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "spool-{name}-{}-{}.sock",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn client_and_server_round_trip_over_a_real_unix_socket() {
    let socket = temp_socket("roundtrip");
    let server = RpcServer::bind(&socket).unwrap();
    let client = RpcClient::new(&socket);

    let server_thread = thread::spawn(move || {
        server
            .serve_next(|request| {
                assert_eq!(request.method, "status");
                (
                    RPCResponse {
                        id: request.id,
                        success: true,
                        data: Some(serde_json::json!({"daemon": "running"})),
                        error: None,
                    },
                    AfterResponse::Continue,
                )
            })
            .unwrap();
    });

    let response = client
        .call(
            RPCRequest {
                id: "fixture-id".into(),
                method: "status".into(),
                params: None,
            },
            Duration::from_secs(1),
        )
        .unwrap();
    server_thread.join().unwrap();

    assert!(response.success);
    assert_eq!(response.data.unwrap()["daemon"].as_str(), Some("running"));
}

#[test]
fn stale_socket_without_a_listener_is_removed_before_binding() {
    let socket = temp_socket("stale");
    let stale_listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    drop(stale_listener);
    assert!(
        socket.exists(),
        "closing a listener leaves a stale filesystem entry"
    );

    let server = RpcServer::bind(&socket).unwrap();
    assert_eq!(server.socket_path(), socket);
    assert!(socket.exists());
    assert_eq!(
        std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn live_socket_is_never_replaced_by_a_second_bind() {
    let socket = temp_socket("live");
    let first = RpcServer::bind(&socket).unwrap();
    let error = RpcServer::bind(&socket).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    drop(first);
}
