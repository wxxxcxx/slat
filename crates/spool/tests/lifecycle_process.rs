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
use spool_ipc::{RPCRequest, RpcClient};
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(8);

fn temp_paths(name: &str) -> (PathBuf, PathBuf) {
    let root = PathBuf::from("/tmp").join(format!(
        "spool-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    (root.join("spool.sock"), root.join("daemon.log"))
}

fn spawn_daemon(socket: &Path, log: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_spool"))
        .arg("run")
        .env("SPOOL_SOCKET_PATH", socket)
        .env("SPOOL_DAEMON_LOG", log)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn wait_for<F>(mut predicate: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }
    false
}

fn wait_for_exit(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    panic!("daemon did not exit within {TIMEOUT:?}");
}

fn request(id: &str, method: &str) -> RPCRequest {
    RPCRequest {
        id: id.into(),
        method: method.into(),
        params: None,
    }
}

#[test]
fn lifecycle_status_second_instance_and_quit_are_observable() {
    let (socket, log) = temp_paths("status-quit");
    let client = RpcClient::new(&socket);
    let mut daemon = spawn_daemon(&socket, &log);
    assert!(
        wait_for(|| client.is_live()),
        "Rust daemon never became live"
    );

    let status = client.call(request("status-1", "status"), TIMEOUT).unwrap();
    assert!(status.success);
    let data = status.data.unwrap();
    assert_eq!(data["daemon"], "running");
    assert_eq!(data["tilingEnabled"], true);
    assert_eq!(data["managedWindows"], "0");

    let mut second = spawn_daemon(&socket, &log);
    let second_status = wait_for_exit(&mut second);
    assert!(
        !second_status.success(),
        "the second daemon must fail explicitly"
    );
    assert!(
        daemon.try_wait().unwrap().is_none(),
        "the first daemon must stay alive"
    );

    let quit = client
        .call(request("quit-1", "quit"), Duration::from_secs(30))
        .unwrap();
    assert!(quit.success);
    assert_eq!(quit.data.unwrap()["status"], "shutting_down");

    let daemon_status = wait_for_exit(&mut daemon);
    assert!(
        daemon_status.success(),
        "quit must exit the daemon with status 0"
    );
    assert!(!socket.exists(), "quit must remove the live socket");
    assert!(!client.is_live());

    let log_text = std::fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("\"stage\":\"appkit_ready\""));
    assert!(log_text.contains("\"stage\":\"ipc_ready\""));
    assert!(log_text.contains("\"stage\":\"rpc_answered\""));
    assert!(log_text.contains("\"stage\":\"stopped\""));
}

#[test]
fn sigkill_leaves_a_stale_socket_that_the_next_start_recovers() {
    let (socket, log) = temp_paths("sigkill");
    let client = RpcClient::new(&socket);
    let mut killed = spawn_daemon(&socket, &log);
    assert!(wait_for(|| client.is_live()), "daemon never became live");

    killed.kill().unwrap();
    let killed_status = wait_for_exit(&mut killed);
    assert!(!killed_status.success());
    assert!(
        socket.exists(),
        "SIGKILL is expected to leave the socket entry behind"
    );

    let mut recovered = spawn_daemon(&socket, &log);
    assert!(
        wait_for(|| client.is_live()),
        "the next daemon did not recover the stale socket"
    );
    let status = client
        .call(request("status-after-kill", "status"), TIMEOUT)
        .unwrap();
    assert!(status.success);

    let quit = client
        .call(request("quit-after-kill", "quit"), TIMEOUT)
        .unwrap();
    assert!(quit.success);
    assert!(wait_for_exit(&mut recovered).success());
}

#[test]
fn quit_without_a_connected_reader_still_cleans_up_and_exits() {
    let (socket, log) = temp_paths("quit-disconnect");
    let client = RpcClient::new(&socket);
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_spool"))
        .arg("run")
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .env("SPOOL_E2E_QUIT_RESPONSE_DELAY_MS", "400")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(wait_for(|| client.is_live()), "daemon never became live");

    {
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream
            .write_all(br#"{"id":"quit-no-reader","method":"quit"}"#)
            .unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(150));
    }

    let status = wait_for_exit(&mut daemon);
    assert!(
        status.success(),
        "quit must finish cleanup even when the client disconnects"
    );
    assert!(!socket.exists(), "quit must remove the socket");
    let log_text = std::fs::read_to_string(&log).unwrap();
    assert!(log_text.contains("\"stage\":\"stopped\""));
    assert!(log_text.contains("\"reason\":\"quit_rpc\""));
}

#[test]
fn daemon_start_reports_a_legacy_init_lua_once_without_reading_or_rewriting_it() {
    let (socket, log) = temp_paths("legacy-lua-startup");
    let home = socket.parent().unwrap().join("home");
    let config_dir = home.join(".config/spool");
    fs::create_dir_all(&config_dir).unwrap();
    let legacy = config_dir.join("init.lua");
    let legacy_source = "keys = { { chord = \"alt+p\", action = \"quit\" } }\n";
    fs::write(&legacy, legacy_source).unwrap();

    let client = RpcClient::new(&socket);
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_spool"))
        .arg("run")
        .env("CFFIXED_USER_HOME", &home)
        .env("HOME", &home)
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_for(|| client.is_live()),
        "daemon with a legacy init.lua never became live"
    );
    let quit = client
        .call(request("quit-legacy-lua", "quit"), Duration::from_secs(30))
        .unwrap();
    assert!(quit.success);
    assert!(wait_for_exit(&mut daemon).success());

    let stderr = String::from_utf8(daemon.wait_with_output().unwrap().stderr).unwrap();
    assert!(
        stderr.contains("Lua config support was removed"),
        "{stderr}"
    );
    assert!(stderr.contains(&legacy.display().to_string()), "{stderr}");
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.contains("Lua config support was removed"))
            .count(),
        1,
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&legacy).unwrap(), legacy_source);
    let _ = fs::remove_dir_all(socket.parent().unwrap());
}
