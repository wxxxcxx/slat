use crate::*;

#[derive(Clone, Default)]
pub(crate) struct ProbeDiagnostics(pub(crate) Rc<RefCell<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for ProbeDiagnostics {
    fn is_enabled(&self, level: slat_platform_api::legacy::DiagnosticLevel) -> bool {
        level != slat_platform_api::legacy::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        probe_log!(
            "probe_diagnostic={:?} message:{:?} fields:{:?}",
            event.level,
            event.message,
            event.fields
        );
        self.0.borrow_mut().push(event);
    }
}

pub(super) fn spawn_restore_daemon(
    daemon: &Path,
    window_id: WindowId,
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon_with_windows(daemon, &[window_id], root, socket)
}

pub(crate) fn spawn_probe_daemon_with_windows(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(daemon, window_ids, root, socket, false, None, None)
}

/// Spawn a probe daemon that also manages windows the helper creates after
/// startup, identified by the helper pid rather than by a startup id set.
pub(crate) fn spawn_rule_probe_daemon(
    daemon: &Path,
    window_ids: &[WindowId],
    helper_pid: slat_platform_api::legacy::ProcessId,
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(
        daemon,
        window_ids,
        root,
        socket,
        false,
        None,
        Some(helper_pid),
    )
}

pub(crate) fn spawn_probe_daemon_with_engine_loop_stall(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
    stall_milliseconds: u64,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(
        daemon,
        window_ids,
        root,
        socket,
        false,
        Some(stall_milliseconds),
        None,
    )
}

pub(crate) fn spawn_focus_display_probe_daemon(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(daemon, window_ids, root, socket, true, None, None)
}

fn spawn_probe_daemon(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
    focus_display_probe: bool,
    engine_loop_stall_milliseconds: Option<u64>,
    helper_pid: Option<slat_platform_api::legacy::ProcessId>,
) -> Result<Child, ProbeFailure> {
    let output = std::fs::File::create(root.join("daemon.out"))
        .map_err(|error| format!("create daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone daemon output: {error}"))?;
    let mut command = Command::new(daemon);
    command
        .arg("run")
        .env("SLAT_SOCKET_PATH", socket)
        .env("SLAT_DAEMON_LOG", root.join("daemon.log"))
        .env("SLAT_CONFIG_PATH", root.join("config.toml"))
        .env(
            "SLAT_SYSTEM_PROBE_WINDOW_IDS",
            window_ids
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    if focus_display_probe {
        command.env("SLAT_FOCUS_DISPLAY_PROBE", "1");
    }
    if let Some(helper_pid) = helper_pid {
        command.env("SLAT_SYSTEM_PROBE_HELPER_PID", helper_pid.0.to_string());
    }
    if let Some(milliseconds) = engine_loop_stall_milliseconds {
        command.env(
            "SLAT_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS",
            milliseconds.to_string(),
        );
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| ProbeFailure::Failed(format!("spawn restore daemon: {error}")))
}

pub(crate) fn probe_socket_path(label: &str) -> PathBuf {
    PathBuf::from(format!(
        "/tmp/slat-t23-{label}-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ))
}

pub(crate) fn wait_for_log_stage(
    path: &Path,
    stage: &str,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let needle = format!(r#""stage":"{stage}""#);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::read_to_string(path).is_ok_and(|text| text.contains(&needle)) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon did not reach {stage}: {}",
        path.display()
    )))
}

pub(crate) fn wait_for_live_socket(socket: &Path, timeout: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if UnixStream::connect(socket).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "restore daemon socket did not become live: {}",
        socket.display()
    )))
}

pub(crate) fn send_probe_rpc(
    socket: &Path,
    payload: &str,
    timeout: Duration,
) -> Result<String, ProbeFailure> {
    let mut client = UnixStream::connect(socket)
        .map_err(|error| format!("connect to restore daemon: {error}"))?;
    client
        .set_read_timeout(Some(timeout))
        .map_err(|error| format!("set probe RPC timeout: {error}"))?;
    client
        .write_all(payload.as_bytes())
        .map_err(|error| format!("write probe RPC: {error}"))?;
    client
        .shutdown(std::net::Shutdown::Write)
        .map_err(|error| format!("finish probe RPC: {error}"))?;
    let mut response = String::new();
    client
        .read_to_string(&mut response)
        .map_err(|error| format!("read probe RPC response: {error}"))?;
    Ok(response)
}

pub(crate) fn wait_for_child_exit(
    child: &mut Child,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("wait for restore daemon: {error}"))?
        {
            if status.success() {
                return Ok(());
            }
            return Err(ProbeFailure::Failed(format!(
                "restore daemon exited with {status}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    Err(ProbeFailure::Failed(
        "restore daemon did not exit after shutdown".into(),
    ))
}
