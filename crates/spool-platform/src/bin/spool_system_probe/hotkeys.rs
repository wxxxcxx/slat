use super::*;
use crate::restore_probes::{
    send_probe_rpc, wait_for_child_exit, wait_for_live_socket, wait_for_log_stage,
};

pub(super) fn probe_global_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let reconcile_chord = KeyChord::parse("ctrl+alt+grave").unwrap();
    let focus_chord = KeyChord::parse("ctrl+alt+minus").unwrap();
    let toggle_chord = KeyChord::parse("ctrl+alt+equal").unwrap();
    let wrong_chord = KeyChord::parse("ctrl+alt+slash").unwrap();
    let actions = Rc::new(RefCell::new(Vec::<HotkeyAction>::new()));
    let seen = Rc::clone(&actions);
    let mut manager = GlobalHotkeyManager::new(
        [
            KeyBinding {
                chord: reconcile_chord,
                action: HotkeyAction::Reconcile,
                direction: None,
                space_id: None,
                display_id: None,
                follow: false,
            },
            KeyBinding {
                chord: focus_chord,
                action: HotkeyAction::FocusLeft,
                direction: None,
                space_id: None,
                display_id: None,
                follow: false,
            },
            KeyBinding {
                chord: toggle_chord,
                action: HotkeyAction::ToggleTiling,
                direction: None,
                space_id: None,
                display_id: None,
                follow: false,
            },
        ],
        move |binding| seen.borrow_mut().push(binding.action),
    );
    let report = manager.start();
    if !report.tap_created {
        return Err(ProbeFailure::Permission(format!(
            "CGEventTap creation failed: {:?}",
            report.tap_error
        )));
    }
    if !report.local_monitor_active {
        return Err(ProbeFailure::Failed(format!(
            "local monitor fallback was not registered: {:?}",
            report.local_monitor_error
        )));
    }

    let (downstream_tap, downstream_source) = start_downstream_hotkey_tap()?;
    DOWNSTREAM_HOTKEY_KEY_DOWNS.store(0, Ordering::SeqCst);
    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice() != [HotkeyAction::Reconcile] {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "exact hotkey did not dispatch one reconcile action: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "matched CGEventTap key-down reached a downstream listen-only tap".into(),
        ));
    }

    let extra_modifier = ModifierSnapshot(
        ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION | ModifierSnapshot::SHIFT,
    );
    post_probe_hotkey(reconcile_chord.key_code, extra_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 1 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "extra modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    let missing_modifier = ModifierSnapshot(ModifierSnapshot::CONTROL);
    post_probe_hotkey(reconcile_chord.key_code, missing_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 2 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "missing modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(wrong_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "wrong key code was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(focus_chord.key_code, exact_modifiers)?;
    post_probe_hotkey(toggle_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice()
        != [
            HotkeyAction::Reconcile,
            HotkeyAction::FocusLeft,
            HotkeyAction::ToggleTiling,
        ]
    {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "configured focus/toggle actions did not dispatch: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "a matched focus/toggle key-down escaped the consuming tap".into(),
        ));
    }

    manager.disable_session_tap_for_probe();
    if manager.recovery_status().enabled {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "probe could not place the real CGEventTap in disabled state".into(),
        ));
    }
    let recovered = manager.recover_session_tap();
    if !recovered.enabled || recovered.recovery_count == 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "disabled CGEventTap did not recover: {recovered:?}"
        )));
    }

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().len() != 4 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "re-enabled tap did not consume the next matched event".into(),
        ));
    }

    probe_log!(
        "global_hotkey_tap=created consume=pass exact_modifiers=pass recovery=disabled->enabled:{}",
        recovered.recovery_count
    );
    manager.stop();
    stop_downstream_hotkey_tap(downstream_tap, downstream_source);

    probe_daemon_only_hotkeys(root)
}

fn start_downstream_hotkey_tap()
-> Result<(CFRetained<CFMachPort>, CFRetained<CFRunLoopSource>), ProbeFailure> {
    let mask = 1_u64 << CGEventType::KeyDown.0;
    let tap = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(downstream_hotkey_callback),
            std::ptr::null_mut(),
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("downstream CGEventTap creation failed".into()))?;
    let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0).ok_or_else(|| {
        ProbeFailure::Failed("downstream CGEventTap run-loop source failed".into())
    })?;
    let main_loop = CFRunLoop::main()
        .ok_or_else(|| ProbeFailure::Failed("main CFRunLoop unavailable".into()))?;
    main_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    CGEvent::tap_enable(&tap, true);
    Ok((tap, source))
}

fn stop_downstream_hotkey_tap(tap: CFRetained<CFMachPort>, source: CFRetained<CFRunLoopSource>) {
    CGEvent::tap_enable(&tap, false);
    if let Some(main_loop) = CFRunLoop::main() {
        main_loop.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    }
    CFMachPort::invalidate(&tap);
}

unsafe extern "C-unwind" fn downstream_hotkey_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    _user_info: *mut std::ffi::c_void,
) -> *mut CGEvent {
    if event_type == CGEventType::KeyDown {
        let key_code = CGEvent::integer_value_field(
            Some(unsafe { event.as_ref() }),
            CGEventField::KeyboardEventKeycode,
        );
        if [50, 27, 24, 44, 30].contains(&key_code) {
            DOWNSTREAM_HOTKEY_KEY_DOWNS.fetch_add(1, Ordering::SeqCst);
        }
    }
    event.as_ptr()
}

fn post_probe_hotkey(key_code: u16, modifiers: ModifierSnapshot) -> Result<(), ProbeFailure> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
        .ok_or_else(|| ProbeFailure::Failed("create CGEventSource for hotkey probe".into()))?;
    let flags = cg_flags(modifiers);
    for key_down in [true, false] {
        let event = CGEvent::new_keyboard_event(Some(&source), key_code, key_down)
            .ok_or_else(|| ProbeFailure::Failed("create synthetic keyboard event".into()))?;
        CGEvent::set_flags(Some(&event), flags);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    Ok(())
}

fn cg_flags(modifiers: ModifierSnapshot) -> CGEventFlags {
    let mut flags = CGEventFlags::empty();
    if modifiers.0 & ModifierSnapshot::COMMAND != 0 {
        flags |= CGEventFlags::MaskCommand;
    }
    if modifiers.0 & ModifierSnapshot::OPTION != 0 {
        flags |= CGEventFlags::MaskAlternate;
    }
    if modifiers.0 & ModifierSnapshot::CONTROL != 0 {
        flags |= CGEventFlags::MaskControl;
    }
    if modifiers.0 & ModifierSnapshot::SHIFT != 0 {
        flags |= CGEventFlags::MaskShift;
    }
    flags
}

pub(super) fn probe_daemon_only_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("hotkey-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create hotkey daemon probe dir: {error}"))?;
    let config_path = probe_root.join("init.lua");
    fs::write(
        &config_path,
        r#"keys = {
  { chord = "ctrl+alt+grave", action = "toggleTiling" },
  { chord = "ctrl+alt+minus", action = "reconcile" },
  { chord = "ctrl+alt+equal", action = "focusLeft" },
  { chord = "ctrl+alt+rightbracket", action = "quit" },
}
"#,
    )
    .map_err(|error| format!("write hotkey daemon config: {error}"))?;
    let socket = PathBuf::from(format!(
        "/tmp/spool-t24-daemon-only-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let log_path = probe_root.join("daemon.log");
    let output_path = probe_root.join("daemon.out");
    let output = fs::File::create(&output_path)
        .map_err(|error| format!("create hotkey daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone hotkey daemon output: {error}"))?;
    let mut child = Command::new(&daemon)
        .arg("run")
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log_path)
        .env("SPOOL_CONFIG_PATH", &config_path)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| format!("spawn daemon-only hotkey probe: {error}"))?;

    if let Err(error) = wait_for_live_socket(&socket, Duration::from_secs(5))
        .and_then(|_| wait_for_log_stage(&log_path, "hotkeys_started", Duration::from_secs(3)))
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon log: {}; daemon output: {}",
            fs::read_to_string(&log_path).unwrap_or_default(),
            fs::read_to_string(&output_path).unwrap_or_default()
        )));
    }
    let started_log = fs::read_to_string(&log_path).unwrap_or_default();
    if !started_log.contains(r#""tapCreated":true"#) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only hotkey tap was not created: {started_log}"
        )));
    }

    let status_before = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-before","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_before.contains(r#""tilingEnabled":true"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only status before toggle was unexpected: {status_before}"
        )));
    }

    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+grave").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(
        &log_path,
        r#""action":"toggleTiling""#,
        Duration::from_secs(3),
    )?;
    let status_after = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-after","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_after.contains(r#""tilingEnabled":false"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only toggle hotkey did not change engine state: {status_after}"
        )));
    }

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+minus").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"reconcile""#, Duration::from_secs(3))?;
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+equal").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"focusLeft""#, Duration::from_secs(3))?;

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+rightbracket").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_child_exit(&mut child, Duration::from_secs(8))?;
    let final_log = fs::read_to_string(&log_path).unwrap_or_default();
    for needle in [
        r#""action":"quit""#,
        r#""reason":"hotkey_quit""#,
        r#""stage":"stopped""#,
    ] {
        if !final_log.contains(needle) {
            return Err(ProbeFailure::Failed(format!(
                "daemon-only hotkey log missing {needle}: {final_log}"
            )));
        }
    }
    probe_log!(
        "global_hotkey_daemon_only=app-absent toggle=pass reconcile=pass focus=pass quit=pass"
    );
    Ok(())
}
