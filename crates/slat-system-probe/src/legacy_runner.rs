use crate::*;

pub(crate) fn run_probe(case: Option<ProbeCase>) -> Result<ProbeOutcome, ProbeFailure> {
    let desktop = SystemDesktop::new();
    desktop.ensure_window_snapshot();
    desktop.commit_window_snapshot();
    let permissions = desktop.permissions();
    probe_log!(
        "accessibility_permission={} screen_capture_permission={}",
        yes_no(permissions.accessibility_granted),
        yes_no(permissions.screen_capture_granted)
    );
    emit_probe_event(&format!(
        "{{\"event\":\"permissions\",\"accessibility\":{},\"screen_capture\":{}}}",
        json_string(yes_no(permissions.accessibility_granted)),
        json_string(yes_no(permissions.screen_capture_granted))
    ));
    if !permissions.accessibility_granted {
        return Err(ProbeFailure::Permission(
            "Accessibility is denied to the system probe process".into(),
        ));
    }
    let requires_screen_capture =
        case.is_none_or(|case| matches!(case, ProbeCase::Capture | ProbeCase::EngineLoop));
    if requires_screen_capture && !permissions.screen_capture_granted {
        return Err(ProbeFailure::Permission(
            "Screen Recording is denied to the system probe process".into(),
        ));
    }
    if case == Some(ProbeCase::Env) {
        probe_environment(&desktop)?;
        return Ok(ProbeOutcome::Passed);
    }
    // Every fixture case must create its helper windows on the same canonical
    // user Space: AXWindows lists only the active Space, and a per-Space AppKit
    // surface binds to whichever Space is frontmost when it first orders in.
    // The read-only cases keep their agent-safe promise and do not touch the
    // desktop.
    let prepared_space = match case {
        Some(case) if !case.prepares_user_space() => None,
        _ => {
            let require_target = case.is_some_and(ProbeCase::needs_target_user_space);
            match prepare_probe_space(&desktop, require_target)? {
                ProbeSpacePrep::Ready { original, .. } => Some(original),
                ProbeSpacePrep::Skip(reason) => return Ok(ProbeOutcome::Skipped(reason)),
            }
        }
    };
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("system probe must run on the main thread".into()))?;

    // The Underlay and Overlay-slot contracts' `NSWindow.windowNumber(at:)`
    // hit tests only run geometrically while this process is frontmost, and
    // the fixture activates its helper below. Prove the contracts here, before
    // that activation: they activate the probe, refuse to read the
    // WindowServer unless it really is frontmost, and hand activation back
    // before the helper takes the front.
    if case.is_some_and(ProbeCase::uses_underlay_contract) {
        verify_underlay_contract()?;
        verify_overlay_slot_contract()?;
        verify_split_divider_contract()?;
    }

    let root = std::env::temp_dir().join(format!(
        "slat-system-probe-{}-{}",
        std::process::id(),
        now_nanos()
    ));
    fs::create_dir_all(&root).map_err(|error| format!("create probe directory: {error}"))?;
    let mut cleanup = ProbeCleanup {
        helper_pid: None,
        root: root.clone(),
    };
    let id_path = root.join("window-id");
    let ready_path = root.join("ready");
    let pid_path = root.join("helper-pid");
    let observation_gate_path = root.join("observation-ready");

    let events = Rc::new(RefCell::new(Vec::<SystemEvent>::new()));
    let mut event_source = SystemEventSources::new();
    let event_sink = Rc::clone(&events);
    event_source.set_on_event(Some(Box::new(move |event| {
        event_sink.borrow_mut().push(event);
    })));
    let mut pointer_source = SystemPointerInput::new();
    let pointer_events = Arc::new(Mutex::new(Vec::<PointerEvent>::new()));
    let pointer_sink = Arc::clone(&pointer_events);
    pointer_source.set_on_pointer_event(Some(Box::new(move |event| {
        pointer_sink.lock().expect("pointer event lock").push(event);
    })));
    event_source
        .start()
        .map_err(|error| ProbeFailure::Failed(format!("start system event sources: {error}")))?;
    pointer_source.start();
    if pointer_source.pointer_monitor_count() != 2 {
        return Err(ProbeFailure::Failed(format!(
            "expected one global and one local mouse monitor, installed {}",
            pointer_source.pointer_monitor_count()
        )));
    }
    let facts = Rc::new(RefCell::new(Vec::<WindowFactChange>::new()));
    let mut observer = SystemWindowObserver::new();
    let fact_sink = Rc::clone(&facts);
    observer.set_on_change(Some(Box::new(move |change| {
        fact_sink.borrow_mut().push(change);
    })));

    let app_bundle = root.join("SlatSystemProbe.app");
    let macos_dir = app_bundle.join("Contents/MacOS");
    fs::create_dir_all(&macos_dir).map_err(|error| format!("create probe app bundle: {error}"))?;
    let helper_executable = macos_dir.join("SlatSystemProbe");
    fs::copy(
        std::env::current_exe().expect("probe executable path"),
        &helper_executable,
    )
    .map_err(|error| format!("copy probe helper executable: {error}"))?;
    fs::write(
        app_bundle.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>SlatSystemProbe</string>
<key>CFBundleIdentifier</key><string>com.example.slat.system.probe</string>
<key>CFBundleName</key><string>SlatSystemProbe</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
"#,
    )
    .map_err(|error| format!("write probe Info.plist: {error}"))?;
    let mut open = Command::new("/usr/bin/open");
    open.arg("-n")
        .arg(&app_bundle)
        .arg("--args")
        .arg("--window-helper")
        .arg(&id_path)
        .arg(&ready_path)
        .arg(&pid_path)
        .arg(&observation_gate_path);
    if case == Some(ProbeCase::WindowSpace) {
        open.arg("--split-fixture");
    }
    if case == Some(ProbeCase::InputSlotDrag) {
        open.arg("--slot-drag-fixture");
    }
    if matches!(
        case,
        Some(
            ProbeCase::Rules
                | ProbeCase::RulesIgnore
                | ProbeCase::RulesUndo
                | ProbeCase::RulesDisabled
                | ProbeCase::RulesAdopt
        )
    ) {
        open.arg("--rule-fixture")
            .arg(root.join("rule-create-window"))
            .arg(root.join("rule-new-window-id"));
    }
    let open_status = open
        .status()
        .map_err(|error| format!("launch AppKit helper through LaunchServices: {error}"))?;
    if !open_status.success() {
        return Err(ProbeFailure::Failed(format!(
            "LaunchServices helper launch exited with {open_status}"
        )));
    }
    wait_for_file_path(&ready_path, Duration::from_secs(8))?;
    let window_ids = wait_for_window_ids_path(&id_path, Duration::from_secs(8))?;
    let window_id = *window_ids
        .first()
        .expect("helper reports at least one window");
    let helper_pid = wait_for_pid_path(&pid_path, Duration::from_secs(8))?;
    cleanup.helper_pid = Some(helper_pid);
    // Activate through the shared probe seam so only the helper app is activated
    // with empty options. Requesting the all-windows flag would raise every
    // window of the app and can move the user across Spaces (ADR-0026).
    let _ = desktop.activate_application(helper_pid);

    if !wait_for_ax_window_id(helper_pid, window_id)? {
        return Err(ProbeFailure::Failed(format!(
            "AX did not resolve CGWindowID #{} for pid {}",
            window_id.0, helper_pid.0
        )));
    }
    probe_log!(
        "ax_cg_window_id=matched:{} pid:{}",
        window_id.0,
        helper_pid.0
    );

    // Observe only the helper rather than every running application. Observing
    // the whole application list queues a long AX batch on the observer worker
    // and the helper's registration can then land after the fixture's first
    // window actions, which loses `appeared`.
    let helper_failures = observer.observe_applications(&[helper_pid]);
    if let Some(failure) = helper_failures
        .iter()
        .find(|failure| failure.pid == helper_pid)
    {
        return Err(ProbeFailure::Failed(format!(
            "could not observe helper pid {}: {}",
            helper_pid.0, failure.reason
        )));
    }
    if observer.observed_application_count() == 0 {
        return Err(ProbeFailure::Failed(
            "window observer did not retain the helper application".into(),
        ));
    }
    // Lifecycle check: stopping must return the observer to zero observations.
    observer.stop();
    if observer.observed_application_count() != 0 {
        return Err(ProbeFailure::Failed(format!(
            "window observer lifecycle mismatch: after_stop={}",
            observer.observed_application_count()
        )));
    }
    // A launch event can arrive after the application's first window already
    // exists, and AX never replays `AXWindowCreated` for it. Registration must
    // report the windows it enumerates as `Appeared`; measure that round trip
    // on this machine, then clear the facts so the six-kind sequence below
    // still proves that later `AXWindowCreated` notifications arrive.
    //
    // `AXWindows` only lists the active Space's windows (ADR-0034). A helper
    // launched while a fullscreen application owns the active Space creates its
    // windows on the user desktop that hosted it, so registration enumerates
    // nothing — correctly. Establish that precondition first; otherwise this
    // assertion reads a normal Space fact as a missed `Appeared`.
    let existing = &window_ids[..window_ids.len().min(3)];
    let scope =
        await_launch_registration_scope(&desktop, existing, LAUNCH_REGISTRATION_SPACE_TIMEOUT)?;
    let active_space = match scope {
        LaunchRegistrationScope::Observable { active_space } => active_space,
        LaunchRegistrationScope::Elsewhere {
            active_space,
            windows_elsewhere,
        } => {
            return Ok(ProbeOutcome::Skipped(format!(
                "launch registration requires the helper windows on the active Space: active Space \
                 #{} ({:?}) does not contain helper windows {}; `AXWindows` only lists the active \
                 Space (ADR-0034). Run the case from a user desktop Space.",
                active_space.0,
                active_space_kind(&desktop, active_space),
                describe_windows(&windows_elsewhere)
            )));
        }
        LaunchRegistrationScope::Unreadable { reason } => {
            return Ok(ProbeOutcome::Unverified(format!(
                "launch registration scope could not be established: {reason}"
            )));
        }
    };
    probe_log!(
        "launch_registration_space=active:{} kind:{:?}",
        active_space.0,
        active_space_kind(&desktop, active_space)
    );
    let registered_at = Instant::now();
    let failures = observer.observe_application_event(helper_pid);
    if let Some(failure) = failures.iter().find(|failure| failure.pid == helper_pid) {
        return Err(ProbeFailure::Failed(format!(
            "could not observe helper pid {}: {}",
            helper_pid.0, failure.reason
        )));
    }
    if observer.observed_application_count() == 0 {
        return Err(ProbeFailure::Failed(
            "window observer did not retain the helper application".into(),
        ));
    }
    let existing_deadline = Instant::now() + LAUNCH_REGISTRATION_TIMEOUT;
    while Instant::now() < existing_deadline
        && !existing.iter().all(|window_id| {
            facts
                .borrow()
                .iter()
                .any(|fact| matches!(fact, WindowFactChange::Appeared(id) if id == window_id))
        })
    {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.02, false);
    }
    let appeared = facts
        .borrow()
        .iter()
        .filter_map(|fact| match fact {
            WindowFactChange::Appeared(id) if existing.contains(id) => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    let missed = existing
        .iter()
        .filter(|window_id| !appeared.contains(window_id))
        .copied()
        .collect::<Vec<_>>();
    if !missed.is_empty() {
        // Evidence the old message lacked: what the observer reported, what CG
        // still sees, where the helper windows live, and which AX failures the
        // worker recorded. Without these a miss is indistinguishable from an
        // unreadable application or a wrong Space.
        let memberships = describe_window_space_reads(&desktop, existing);
        let cg_windows = helper_window_inventory_count(&desktop, helper_pid);
        let worker_failures = observer.observe_applications(&[helper_pid]);
        return Err(ProbeFailure::Failed(format!(
            "launch registration did not report existing windows as appeared: missing {missed:?}; \
             appeared {appeared:?} within {:?}; active Space #{}, helper window Spaces {memberships}; \
             CG lists {cg_windows} helper window(s); observer failures {worker_failures:?}",
            registered_at.elapsed(),
            active_space.0,
        )));
    }
    probe_log!(
        "launch_observation=appeared:{} elapsed_ms:{:.1}",
        existing.len(),
        registered_at.elapsed().as_secs_f64() * 1000.0
    );
    facts.borrow_mut().clear();
    // The helper's window fact sequence is relative to this gate, not to helper
    // launch: AX never replays `AXWindowCreated` for windows that already exist
    // when the observer attaches, so the second window must be created after
    // registration. The helper still waits 500ms after the gate, which is ample
    // for the observer worker to apply the queued `Observe` command.
    fs::write(&observation_gate_path, b"observe\n")
        .map_err(|error| format!("write observation gate: {error}"))?;

    if CFRunLoop::current().is_none() {
        return Err(ProbeFailure::Failed("current CFRunLoop unavailable".into()));
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.2, false);
        let seen = facts
            .borrow()
            .iter()
            .map(fact_kind)
            .collect::<BTreeSet<_>>();
        if [
            "appeared",
            "moved",
            "resized",
            "minimized",
            "restored",
            "vanished",
        ]
        .into_iter()
        .all(|kind| seen.contains(kind))
            && events
                .borrow()
                .iter()
                .any(|event| matches!(event, SystemEvent::ApplicationActivated(_)))
        {
            break;
        }
    }
    let seen_facts = facts
        .borrow()
        .iter()
        .map(fact_kind)
        .collect::<BTreeSet<_>>();
    let expected_facts: BTreeSet<&str> = [
        "appeared",
        "moved",
        "resized",
        "minimized",
        "restored",
        "vanished",
    ]
    .into_iter()
    .collect();
    if seen_facts != expected_facts {
        return Err(ProbeFailure::Failed(format!(
            "AX window notification set mismatch: expected {:?}, got {:?}",
            expected_facts, seen_facts
        )));
    }
    probe_log!(
        "ax_window_notifications={:?}",
        expected_facts.iter().copied().collect::<Vec<_>>()
    );
    wait_for_helper_settled(&desktop, window_id, &root)?;

    if let Some(case) = case {
        // The six-kind notification contract is already asserted above. Keeping
        // the observer attached through the case would make the probe retire
        // its own snapshot generations: the helper's window actions arrive as
        // `WindowFactChange`s while the case runs, and any invalidation during
        // a 1.1-1.9s whole-session capture drops that entire generation
        // (ADR-0034). The case's contract is about reading facts, not about
        // observing them, so the observer stops before the case runs; the
        // legacy all-in-one path re-attaches it below.
        observer.stop();
        let fixture = ProbeFixture {
            desktop: &desktop,
            marker,
            window_ids: &window_ids,
            helper_pid,
            root: &root,
            events: &events,
            pointer_events: &pointer_events,
        };
        let outcome = run_selected_case(case, &fixture);
        if let Some(original) = prepared_space {
            restore_probe_space(&desktop, original);
        }
        event_source.stop();
        return outcome;
    }

    verify_system_events(&events)?;

    probe_mouse_monitors(&desktop, marker, window_id, helper_pid, &pointer_events)?;

    // Exercise exact modifier matching before the Space-switch probe changes
    // the active desktop context. Both remain real system probes; this order
    // prevents the desktop transition from racing the synthetic key stream.
    probe_global_hotkeys(&root)?;

    // The first lifecycle pass deliberately stopped the observer. Reattach it
    // for the real window-fact and geometry probes below.
    let _ = observer.observe_applications(&[helper_pid]);

    let result = probe_window(&desktop, &window_ids, helper_pid, &root).and_then(|_| {
        let displays = desktop
            .displays()
            .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
        probe_focus(&desktop, &window_ids, display.visible_frame)
            .and_then(|_| probe_floating(&desktop, &window_ids, display.visible_frame))
    });
    if result.is_ok() {
        let shutdown_result = probe_shutdown_restore_paths(&desktop, &window_ids, &root)
            .and_then(|_| probe_restore_skip_boundaries(&desktop, &window_ids, helper_pid, &root));
        if let Err(error) = shutdown_result {
            observer.stop();
            event_source.stop();
            return Err(error);
        }
        if let Some(application) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
        {
            let _ = application.terminate();
        }
        let termination_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < termination_deadline
            && !events
                .borrow()
                .iter()
                .any(|event| matches!(event, SystemEvent::ApplicationTerminated(_)))
        {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        }
        if !events
            .borrow()
            .iter()
            .any(|event| matches!(event, SystemEvent::ApplicationTerminated(_)))
        {
            return Err(ProbeFailure::Failed(
                "system event source did not report application termination".into(),
            ));
        }
        probe_log!("system_event_sources=applicationTerminated");
    }

    observer.stop();
    event_source.stop();
    if let Some(original) = prepared_space {
        restore_probe_space(&desktop, original);
    }
    result.map(|()| ProbeOutcome::Passed)
}
