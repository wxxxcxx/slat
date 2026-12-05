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
use spool_ipc::{AfterResponse, RPCRequest, RPCResponse, RpcCallError, RpcClient, RpcServer};
use std::io::{Read, Write};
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

fn status_request(id: &str) -> RPCRequest {
    RPCRequest {
        id: id.into(),
        method: "status".into(),
        params: None,
    }
}

/// Binds and drops a listener so the socket file exists with nothing behind
/// it — the state a crashed or killed daemon leaves behind.
fn stale_socket(name: &str) -> std::path::PathBuf {
    let socket = temp_socket(name);
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    drop(listener);
    socket
}

/// Accepts one connection on an already-bound listener, reads the request
/// and hands the stream to `reply`. Binding happens on the caller's thread so
/// the client can never race the bind.
fn raw_server(
    listener: std::os::unix::net::UnixListener,
    reply: impl FnOnce(&mut std::os::unix::net::UnixStream),
) {
    let (mut stream, _) = listener.accept().unwrap();
    let mut buffer = [0_u8; 4096];
    let _ = stream.read(&mut buffer);
    reply(&mut stream);
}

#[test]
fn classified_call_reports_a_missing_socket_as_connect_not_found() {
    let socket = temp_socket("missing");
    assert!(!socket.exists());
    let error = RpcClient::new(&socket)
        .call_classified(status_request("missing"), Duration::from_secs(1))
        .unwrap_err();
    assert!(matches!(&error, RpcCallError::Connect(error)
        if error.kind() == std::io::ErrorKind::NotFound));
    assert!(error.is_daemon_unreachable());
    assert_eq!(error.into_io_error().kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn classified_call_reports_a_stale_socket_as_connect_connection_refused() {
    let socket = stale_socket("refused");
    assert!(socket.exists());
    let error = RpcClient::new(&socket)
        .call_classified(status_request("refused"), Duration::from_secs(1))
        .unwrap_err();
    assert!(matches!(&error, RpcCallError::Connect(error)
        if error.kind() == std::io::ErrorKind::ConnectionRefused));
    assert!(error.is_daemon_unreachable());
    std::fs::remove_file(&socket).unwrap();
}

#[test]
fn classified_call_reports_a_server_that_never_answers_as_timeout() {
    let socket = temp_socket("timeout");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let server =
        thread::spawn(move || raw_server(listener, |_| thread::sleep(Duration::from_millis(300))));
    let error = RpcClient::new(&socket)
        .call_classified(status_request("timeout"), Duration::from_millis(50))
        .unwrap_err();
    assert!(matches!(&error, RpcCallError::Timeout(error)
        if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)));
    assert!(!error.is_daemon_unreachable());
    server.join().unwrap();
}

#[test]
fn classified_call_reports_non_json_response_as_protocol() {
    let socket = temp_socket("protocol");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        raw_server(listener, |stream| {
            stream.write_all(b"not json at all").unwrap();
        })
    });
    let error = RpcClient::new(&socket)
        .call_classified(status_request("protocol"), Duration::from_secs(1))
        .unwrap_err();
    assert!(matches!(&error, RpcCallError::Protocol(_)));
    assert!(!error.is_daemon_unreachable());
    assert!(error.to_string().contains("protocol"), "{error}");
    server.join().unwrap();
}

#[test]
fn classified_call_reports_an_empty_response_as_protocol() {
    let socket = temp_socket("empty");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || raw_server(listener, |_| {}));
    let error = RpcClient::new(&socket)
        .call_classified(status_request("empty"), Duration::from_secs(1))
        .unwrap_err();
    assert!(matches!(&error, RpcCallError::Protocol(_)));
    assert!(!error.is_daemon_unreachable());
    server.join().unwrap();
}

#[test]
fn legacy_call_keeps_returning_the_plain_io_error() {
    let socket = temp_socket("legacy");
    let error = RpcClient::new(&socket)
        .call(status_request("legacy"), Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    let _: &dyn std::error::Error = &error;
}
