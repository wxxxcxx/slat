use super::*;

pub(super) struct ProbeStandIns;

impl StandInPresenter for ProbeStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: Rect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

#[derive(Clone, Default)]
pub(super) struct ProbeDiagnostics(pub(super) Rc<RefCell<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for ProbeDiagnostics {
    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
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

pub(super) fn probe_shutdown_restore_paths(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("shutdown display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for shutdown restore probe".into()))?;

    park_for_restore(desktop, window_ids[0], visible)?;
    let quit_root = root.join("daemon-quit");
    fs::create_dir_all(&quit_root).map_err(|error| format!("create quit probe dir: {error}"))?;
    let quit_socket = probe_socket_path("quit");
    let mut quit_child = spawn_restore_daemon(&daemon, window_ids[0], &quit_root, &quit_socket)?;
    if let Err(error) = wait_for_live_socket(&quit_socket, Duration::from_secs(5)) {
        let _ = quit_child.kill();
        let _ = quit_child.wait();
        let output = fs::read_to_string(quit_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(quit_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &quit_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    let quit_response = send_probe_rpc(
        &quit_socket,
        r#"{"id":"system-probe-quit","method":"quit"}"#,
        Duration::from_secs(12),
    )?;
    if !quit_response.contains(r#""success":true"#) || !quit_response.contains(r#""unrestored":0"#)
    {
        let _ = quit_child.kill();
        return Err(ProbeFailure::Failed(format!(
            "quit RPC did not report a completed restore: {quit_response}"
        )));
    }
    wait_for_child_exit(&mut quit_child, Duration::from_secs(8))?;
    assert_restore_log(&quit_root.join("daemon.log"), "quit_rpc", true)?;
    assert_restored_visible(desktop, window_ids[0], visible, "quit")?;

    park_for_restore(desktop, window_ids[1], visible)?;
    let signal_root = root.join("daemon-signal");
    fs::create_dir_all(&signal_root)
        .map_err(|error| format!("create signal probe dir: {error}"))?;
    let signal_socket = probe_socket_path("signal");
    let mut signal_child =
        spawn_restore_daemon(&daemon, window_ids[1], &signal_root, &signal_socket)?;
    if let Err(error) = wait_for_live_socket(&signal_socket, Duration::from_secs(5)) {
        let _ = signal_child.kill();
        let _ = signal_child.wait();
        let output = fs::read_to_string(signal_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(signal_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &signal_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    unsafe { libc::kill(signal_child.id() as i32, libc::SIGTERM) };
    wait_for_child_exit(&mut signal_child, Duration::from_secs(8))?;
    assert_restore_log(&signal_root.join("daemon.log"), "signal", false)?;
    assert_restored_visible(desktop, window_ids[1], visible, "signal")?;
    probe_log!("quit_signal_restore=quitRpc,signal exactly_once");
    Ok(())
}

fn spawn_restore_daemon(
    daemon: &Path,
    window_id: WindowId,
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon_with_windows(daemon, &[window_id], root, socket)
}

pub(super) fn spawn_probe_daemon_with_windows(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(daemon, window_ids, root, socket, false, None)
}

pub(super) fn spawn_probe_daemon_with_engine_loop_stall(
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
    )
}

pub(super) fn spawn_focus_display_probe_daemon(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    spawn_probe_daemon(daemon, window_ids, root, socket, true, None)
}

fn spawn_probe_daemon(
    daemon: &Path,
    window_ids: &[WindowId],
    root: &Path,
    socket: &Path,
    focus_display_probe: bool,
    engine_loop_stall_milliseconds: Option<u64>,
) -> Result<Child, ProbeFailure> {
    let output = std::fs::File::create(root.join("daemon.out"))
        .map_err(|error| format!("create daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone daemon output: {error}"))?;
    let mut command = Command::new(daemon);
    command
        .arg("run")
        .env("SPOOL_SOCKET_PATH", socket)
        .env("SPOOL_DAEMON_LOG", root.join("daemon.log"))
        .env("SPOOL_CONFIG_PATH", root.join("init.lua"))
        .env(
            "SPOOL_SYSTEM_PROBE_WINDOW_IDS",
            window_ids
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    if focus_display_probe {
        command.env("SPOOL_FOCUS_DISPLAY_PROBE", "1");
    }
    if let Some(milliseconds) = engine_loop_stall_milliseconds {
        command.env(
            "SPOOL_SYSTEM_PROBE_ENGINE_LOOP_STALL_MS",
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

pub(super) fn probe_socket_path(label: &str) -> PathBuf {
    PathBuf::from(format!(
        "/tmp/spool-t23-{label}-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ))
}

pub(super) fn wait_for_log_stage(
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

pub(super) fn wait_for_live_socket(socket: &Path, timeout: Duration) -> Result<(), ProbeFailure> {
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

pub(super) fn send_probe_rpc(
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

pub(super) fn wait_for_child_exit(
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

fn assert_restore_log(path: &Path, reason: &str, expect_rpc: bool) -> Result<(), ProbeFailure> {
    let text = fs::read_to_string(path).map_err(|error| format!("read restore log: {error}"))?;
    for stage in [
        "shutdown_restore_started",
        "shutdown_restore_completed",
        "stopped",
    ] {
        let count = text.matches(&format!(r#""stage":"{stage}""#)).count();
        if count != 1 {
            return Err(ProbeFailure::Failed(format!(
                "shutdown stage {stage} ran {count} times: {text}"
            )));
        }
    }
    let started = text
        .find(r#""stage":"shutdown_restore_started""#)
        .expect("checked start stage");
    let completed = text
        .find(r#""stage":"shutdown_restore_completed""#)
        .expect("checked completion stage");
    let stopped = text
        .find(r#""stage":"stopped""#)
        .expect("checked stopped stage");
    if !(started < completed && completed < stopped && text.contains(reason)) {
        return Err(ProbeFailure::Failed(format!(
            "shutdown restore ordering/reason mismatch: {text}"
        )));
    }
    let rpc_answered = text.matches(r#""stage":"rpc_answered""#).count();
    if expect_rpc {
        let answered = text
            .find(r#""stage":"rpc_answered""#)
            .ok_or_else(|| ProbeFailure::Failed("quit log omitted RPC response".into()))?;
        if !(completed < answered && answered < stopped) {
            return Err(ProbeFailure::Failed(
                "quit response was not written after restore completed".into(),
            ));
        }
        if rpc_answered != 1 {
            return Err(ProbeFailure::Failed(format!(
                "quit response was written {rpc_answered} times"
            )));
        }
    } else if rpc_answered != 0 {
        return Err(ProbeFailure::Failed(
            "signal shutdown wrote an RPC response".into(),
        ));
    }
    Ok(())
}

fn park_for_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
) -> Result<(), ProbeFailure> {
    let offscreen = Rect::new(
        visible.origin.x + visible.size.width - 1.0,
        visible.origin.y + visible.size.height / 2.0 - 300.0,
        600.0,
        600.0,
    );
    SystemWindowWriter::new()
        .park(window_id, offscreen)
        .map_err(|error| ProbeFailure::Failed(format!("park shutdown helper: {error}")))?;
    let frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("shutdown park readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("shutdown parked frame unreadable".into()))?;
    if !is_offscreen(frame, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "shutdown helper did not remain parked: {frame:?}"
        )));
    }
    Ok(())
}

fn assert_restored_visible(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} restore readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} restore frame unreadable")))?;
    if !frame_is_visible(frame, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "{label} left helper offscreen: {frame:?}"
        )));
    }
    probe_log!(
        "shutdown_restore={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        window_id.0,
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y
    );
    Ok(())
}

pub(super) fn probe_restore_skip_boundaries(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: spool_domain::ProcessId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("boundary display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for restore boundaries".into()))?;
    let writer = SystemWindowWriter::new();
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);

    park_for_restore(desktop, window_ids[2], visible)?;
    writer
        .minimize(window_ids[2])
        .map_err(|error| ProbeFailure::Failed(format!("minimize restore boundary: {error}")))?;
    wait_for_window_fact(window_ids[2], Duration::from_secs(3), |window| {
        window.is_minimized
    })?;
    let before_minimized = desktop
        .live_window(window_ids[2])
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    let unrestored = service.graceful_restore(window_ids, &[]);
    let after_minimized = desktop
        .live_window(window_ids[2])
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    if unrestored != 0 || before_minimized != after_minimized {
        return Err(ProbeFailure::Failed(format!(
            "minimized helper was treated as unrestored or moved: before={before_minimized:?} after={after_minimized:?} count={unrestored}"
        )));
    }
    probe_log!("graceful_restore_boundary=minimized left_alone");

    park_for_restore(desktop, window_ids[0], visible)?;
    let frame = desktop
        .live_window(window_ids[0])
        .map_err(|error| ProbeFailure::Failed(format!("hide boundary frame read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("hide boundary frame unreadable".into()))?;
    let activation_click = post_mouse_pair_async(center(frame), CGEventFlags::empty());
    pump_main_loop(Duration::from_millis(350));
    activation_click
        .join()
        .map_err(|_| ProbeFailure::Failed("hide boundary activation click failed".into()))?;
    if !desktop.activate_application(helper_pid) {
        return Err(ProbeFailure::Failed(
            "NSRunningApplication could not activate the hide-boundary helper".into(),
        ));
    }
    let activation_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < activation_deadline
        && !desktop.application_is_active(helper_pid)
    {
        pump_main_loop(Duration::from_millis(50));
    }
    if !desktop.application_is_active(helper_pid) {
        return Err(ProbeFailure::Failed(
            "hide-boundary helper never became the active application".into(),
        ));
    }
    if unsafe { libc::kill(helper_pid.0, libc::SIGUSR1) } != 0 {
        return Err(ProbeFailure::Failed(format!(
            "request helper hide: {}",
            std::io::Error::last_os_error()
        )));
    }
    let status_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < status_deadline
        && !probe_root.join("visibility-status").is_file()
    {
        pump_main_loop(Duration::from_millis(50));
    }
    let visibility_status = fs::read_to_string(probe_root.join("visibility-status"))
        .unwrap_or_else(|_| "<missing>".into());
    let hidden_deadline = std::time::Instant::now() + Duration::from_secs(4);
    let mut hidden_observed = false;
    while std::time::Instant::now() < hidden_deadline {
        let mut filter = WindowFilterOptions::anywhere_any_window();
        filter.excludes_own_process_windows = false;
        let metadata = desktop.windows(filter, None).unwrap_or_default();
        let hidden_by_window_server = metadata
            .iter()
            .find(|window| window.id == window_ids[0])
            .is_some_and(|window| !window.is_on_screen);
        let hidden_by_ax = desktop
            .live_window(window_ids[0])
            .ok()
            .flatten()
            .is_none_or(|window| window.is_hidden);
        if hidden_by_window_server || hidden_by_ax {
            hidden_observed = true;
            break;
        }
        pump_main_loop(Duration::from_millis(50));
    }
    if hidden_observed {
        let before_hidden = desktop
            .live_window(window_ids[0])
            .ok()
            .flatten()
            .and_then(|window| window.frame);
        let unrestored = service.graceful_restore(&[window_ids[0]], &[]);
        let after_hidden = desktop
            .live_window(window_ids[0])
            .ok()
            .flatten()
            .and_then(|window| window.frame);
        if unrestored != 0 || before_hidden != after_hidden {
            return Err(ProbeFailure::Failed(format!(
                "hidden helper was treated as unrestored or moved: before={before_hidden:?} after={after_hidden:?} count={unrestored}"
            )));
        }
        probe_log!("graceful_restore_boundary=hidden left_alone");
    } else {
        let _ = unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) };
        return Err(ProbeFailure::Failed(format!(
            "real hide boundary could not be established through helper NSWindow.orderOut; helper_status={visibility_status:?}"
        )));
    }
    if unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) } != 0 {
        return Err(ProbeFailure::Failed(format!(
            "request helper unhide: {}",
            std::io::Error::last_os_error()
        )));
    }

    let mut filter = WindowFilterOptions::anywhere_any_window();
    filter.excludes_own_process_windows = false;
    let unreadable = desktop
        .windows(filter, None)
        .map_err(|error| ProbeFailure::Failed(format!("unreadable scan: {error}")))?
        .into_iter()
        .filter_map(|window| desktop.live_window(window.id).ok().flatten())
        .filter(|window| window.frame.is_none())
        .count();
    if unreadable == 0 {
        probe_log!(
            "unreadable_frame=not_observed reason:no_safe_real_window_with_missing_ax_frame"
        );
    } else {
        probe_log!("unreadable_frame=observed count:{unreadable} no_write_attempted");
    }
    let _ = unsafe { libc::kill(helper_pid.0, libc::SIGUSR2) };
    wait_for_window_fact(window_ids[0], Duration::from_secs(3), |window| {
        !window.is_hidden
    })?;
    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(500));
    Ok(())
}

fn wait_for_window_fact(
    window_id: WindowId,
    timeout: Duration,
    predicate: impl Fn(&spool_domain::LiveWindow) -> bool,
) -> Result<(), ProbeFailure> {
    let desktop = SystemDesktop::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(Some(window)) = desktop.live_window(window_id)
            && predicate(&window)
        {
            return Ok(());
        }
        if CFRunLoop::current().is_some() {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.05, false);
        } else {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Err(ProbeFailure::Failed(format!(
        "timed out waiting for restore boundary fact on window #{}",
        window_id.0
    )))
}
