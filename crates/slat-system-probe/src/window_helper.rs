use crate::*;
use dispatch2::DispatchObject;

pub(crate) fn run_window_helper(args: &[String]) {
    let id_path = Path::new(args.get(2).expect("window id path"));
    let ready_path = Path::new(args.get(3).expect("ready path"));
    let _pid_path = Path::new(args.get(4).expect("pid path"));
    let observation_gate_path = PathBuf::from(args.get(5).expect("observation gate path"));
    let split_fixture = args.iter().any(|arg| arg == "--split-fixture");
    let slot_drag_fixture = args.iter().any(|arg| arg == "--slot-drag-fixture");
    let rule_fixture = args
        .iter()
        .position(|arg| arg == "--rule-fixture")
        .and_then(|index| {
            Some((
                PathBuf::from(args.get(index + 1)?),
                PathBuf::from(args.get(index + 2)?),
            ))
        });
    let marker = MainThreadMarker::new().expect("AppKit helper must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    application.finishLaunching();
    let mut windows = Vec::new();
    let mut window_limits = Vec::new();
    for index in 1..=3 {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(180.0, 240.0), NSSize::new(640.0, 480.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setFrame_display(
            NSRect::new(NSPoint::new(180.0, 240.0), NSSize::new(640.0, 480.0)),
            true,
        );
        window.setTitle(&NSString::from_str(&format!("{WINDOW_MARKER} {index}")));
        let (minimum_height, max_width, max_height) =
            helper_window_limits(index, slot_drag_fixture);
        let maximum = NSSize::new(max_width, max_height);
        window.setMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setMaxSize(maximum);
        window.setContentMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setContentMaxSize(maximum);
        window_limits.push(format!(
            "{}:{:.0}x{:.0}-{:.0}x{:.0}",
            index, MIN_SIZE, minimum_height, max_width, max_height
        ));
        unsafe { window.setReleasedWhenClosed(false) };
        window.orderFrontRegardless();
        windows.push(window);
    }
    if !split_fixture {
        let fixed = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(240.0, 280.0), NSSize::new(520.0, 360.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        fixed.setTitle(&NSString::from_str(
            "Slat System Probe Fixed Floating Window",
        ));
        unsafe { fixed.setReleasedWhenClosed(false) };
        fixed.orderFrontRegardless();
        windows.push(fixed);
    }

    let main_window_address = windows
        .first()
        .map(|window| &**window as *const NSWindow as usize)
        .unwrap_or(0);
    let window_ids: Vec<_> = windows
        .iter()
        .map(|window| window.windowNumber() as u32)
        .collect();
    let text = window_ids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let id_path_for_ready = id_path.to_path_buf();
    let ready_path_for_ready = ready_path.to_path_buf();
    let window_limits_for_ready = window_limits.join(" ");
    let window_ids_for_ready = window_ids.clone();
    dispatch_after_to_main(Duration::from_millis(10), move || {
        let marker = MainThreadMarker::new().expect("AppKit helper must run on the main thread");
        let application = NSApplication::sharedApplication(marker);
        // macOS 27 cooperative activation leaves the helper behind an unrelated
        // frontmost application, so the fixture helper must take the front
        // explicitly before the probe asserts focused-window behavior.
        #[allow(deprecated)]
        application.activateIgnoringOtherApps(true);
    });
    dispatch_after_to_main(Duration::from_millis(200), move || {
        if main_window_address != 0 {
            let window = unsafe { &*(main_window_address as *const NSWindow) };
            window.makeKeyAndOrderFront(None);
        }
        fs::write(&id_path_for_ready, format!("{text}\n")).expect("write helper window ids");
        fs::write(&ready_path_for_ready, b"ready\n").expect("write helper ready marker");
        probe_log!(
            "appkit_helper=ready window_ids:{window_ids_for_ready:?} \
             slot_drag_fixture:{slot_drag_fixture} limits:[{window_limits_for_ready}]"
        );
    });

    // The rule fixture can drive any of the helper's windows, including these
    // startup windows: a window that already exists when the daemon starts is
    // the only kind RM-RULES-005 can use. Each raw pointer carries its own
    // retain and stays valid for the helper's lifetime.
    RULE_FIXTURE_WINDOWS.with(|registry| {
        let mut registry = registry.borrow_mut();
        for window in &windows {
            registry.push((
                window.windowNumber() as u32,
                Retained::into_raw(window.clone()) as usize,
            ));
        }
    });

    let window_address = Retained::into_raw(windows.remove(0)) as usize;
    for window in windows {
        let _ = Retained::into_raw(window);
    }
    let visibility_status = id_path
        .parent()
        .expect("helper id path parent")
        .join("visibility-status");
    let helper_sequence_complete = id_path
        .parent()
        .expect("helper id path parent")
        .join("helper-sequence-complete");
    let _visibility_sources = install_helper_visibility_signals(window_address, visibility_status);
    if let Some((trigger, new_id)) = rule_fixture {
        await_rule_window_request(trigger, new_id);
    }
    await_observation_gate(
        window_address,
        observation_gate_path,
        helper_sequence_complete,
    );
    application.run();
}

/// Holds the helper's window fact sequence until the probe confirms that its
/// AX observer is attached. Without this the second window (and the move that
/// precedes the other facts) can be created before registration, and AX does
/// not replay `AXWindowCreated` for existing windows.
pub(crate) fn await_observation_gate(
    window_address: usize,
    gate_path: PathBuf,
    complete_path: PathBuf,
) {
    dispatch_after_to_main(Duration::from_millis(25), move || {
        if gate_path.exists() {
            probe_log!("appkit_helper=observation-gate-open");
            schedule_helper_window_facts(window_address, complete_path);
            return;
        }
        await_observation_gate(window_address, gate_path, complete_path);
    });
}

thread_local! {
    /// Rule-fixture windows by CGWindowID, as retained raw pointers. The
    /// fixture keeps every window alive for the probe's lifetime, so a
    /// pointer remains valid while the probe drives minimize/restore.
    static RULE_FIXTURE_WINDOWS: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) enum RuleFixtureRequest {
    Create(String),
    Minimize(u32),
    Restore(u32),
}

/// One line from the rule fixture trigger. A bare title keeps creating a
/// window; `minimize <id>` / `restore <id>` drive a window the fixture
/// already created (RM-RULES-005's deferred window).
pub(crate) fn parse_rule_fixture_request(line: &str) -> RuleFixtureRequest {
    if let Some(id) = line.strip_prefix("minimize ")
        && let Ok(id) = id.trim().parse::<u32>()
    {
        return RuleFixtureRequest::Minimize(id);
    }
    if let Some(id) = line.strip_prefix("restore ")
        && let Ok(id) = id.trim().parse::<u32>()
    {
        return RuleFixtureRequest::Restore(id);
    }
    RuleFixtureRequest::Create(line.to_owned())
}

pub(crate) fn with_rule_fixture_window(window_id: u32, apply: impl FnOnce(&NSWindow)) -> bool {
    let pointer = RULE_FIXTURE_WINDOWS.with(|windows| {
        windows
            .borrow()
            .iter()
            .find(|(id, _)| *id == window_id)
            .map(|(_, pointer)| *pointer)
    });
    let Some(pointer) = pointer else {
        return false;
    };
    let window = unsafe { &*(pointer as *const NSWindow) };
    apply(window);
    true
}

/// Creates one fixture window per request so a window-rule probe can produce
/// a window *after* its temporary daemon is already running, and drives
/// `minimize <id>` / `restore <id>` for a window it created earlier. The
/// request file names the request; the answer file carries the new CGWindowID.
pub(crate) fn await_rule_window_request(trigger_path: PathBuf, id_path: PathBuf) {
    dispatch_after_to_main(Duration::from_millis(25), move || {
        if let Ok(request) = fs::read_to_string(&trigger_path) {
            let _ = fs::remove_file(&trigger_path);
            let request = request.trim().to_owned();
            match parse_rule_fixture_request(&request) {
                RuleFixtureRequest::Minimize(window_id) => {
                    let found = with_rule_fixture_window(window_id, |window| {
                        window.miniaturize(None);
                    });
                    probe_log!("rule_helper=minimize window_id:{window_id} found:{found}");
                }
                RuleFixtureRequest::Restore(window_id) => {
                    let found = with_rule_fixture_window(window_id, |window| {
                        window.deminiaturize(None);
                    });
                    probe_log!("rule_helper=restore window_id:{window_id} found:{found}");
                }
                RuleFixtureRequest::Create(title) => {
                    let marker =
                        MainThreadMarker::new().expect("rule fixture runs on the main thread");
                    let window = unsafe {
                        NSWindow::initWithContentRect_styleMask_backing_defer(
                            NSWindow::alloc(marker),
                            NSRect::new(NSPoint::new(240.0, 280.0), NSSize::new(560.0, 420.0)),
                            NSWindowStyleMask::Titled
                                | NSWindowStyleMask::Closable
                                | NSWindowStyleMask::Miniaturizable
                                | NSWindowStyleMask::Resizable,
                            NSBackingStoreType::Buffered,
                            false,
                        )
                    };
                    window.setTitle(&NSString::from_str(&title));
                    unsafe { window.setReleasedWhenClosed(false) };
                    window.orderFrontRegardless();
                    let window_id = window.windowNumber() as u32;
                    fs::write(&id_path, format!("{window_id}\n"))
                        .expect("write rule fixture window id");
                    probe_log!("rule_helper=created window_id:{window_id} title:{title:?}");
                    let pointer = Retained::into_raw(window) as usize;
                    RULE_FIXTURE_WINDOWS
                        .with(|windows| windows.borrow_mut().push((window_id, pointer)));
                }
            }
        }
        let trigger = trigger_path.clone();
        let id_path = id_path.clone();
        await_rule_window_request(trigger, id_path);
    });
}

pub(crate) fn schedule_helper_window_facts(window_address: usize, complete_path: PathBuf) {
    dispatch_after_to_main(Duration::from_millis(500), move || {
        let marker = MainThreadMarker::new().expect("helper step runs on main thread");
        let second = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(260.0, 300.0), NSSize::new(480.0, 360.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        second.setTitle(&NSString::from_str("Slat System Probe Second"));
        unsafe { second.setReleasedWhenClosed(false) };
        second.orderFrontRegardless();
        let second_address = Retained::into_raw(second) as usize;
        dispatch_after_to_main(Duration::from_millis(1_900), move || {
            let second = unsafe { &*(second_address as *const NSWindow) };
            second.close();
        });
    });

    dispatch_after_to_main(Duration::from_millis(900), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.setFrameOrigin(NSPoint::new(220.0, 210.0));
    });
    dispatch_after_to_main(Duration::from_millis(1_300), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.setContentSize(NSSize::new(700.0, 520.0));
    });
    dispatch_after_to_main(Duration::from_millis(1_700), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.miniaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(2_100), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.deminiaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(2_700), move || {
        let marker = MainThreadMarker::new().expect("helper hide runs on main thread");
        NSApplication::sharedApplication(marker).hide(None);
    });
    dispatch_after_to_main(Duration::from_millis(3_100), move || {
        let marker = MainThreadMarker::new().expect("helper unhide runs on main thread");
        let application = NSApplication::sharedApplication(marker);
        application.unhide(None);
        #[allow(deprecated)]
        application.activateIgnoringOtherApps(true);
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.makeKeyAndOrderFront(None);
    });
    // Second minimize cycle. `_AXUIElementGetWindow` can time out while AppKit
    // is still animating a miniaturized window, which drops that notification;
    // a repeat keeps the `minimized` fact deterministic without weakening it.
    dispatch_after_to_main(Duration::from_millis(3_600), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.miniaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(4_000), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.deminiaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(4_200), move || {
        fs::write(&complete_path, b"complete\n").expect("write helper sequence marker");
    });
}

pub(crate) fn install_helper_visibility_signals(
    window_address: usize,
    status_path: PathBuf,
) -> Vec<DispatchRetained<DispatchSource>> {
    let mut sources = Vec::new();
    for (signal, hidden) in [(libc::SIGUSR1, true), (libc::SIGUSR2, false)] {
        unsafe { libc::signal(signal, libc::SIG_IGN) };
        let source = unsafe {
            DispatchSource::new(
                std::ptr::addr_of!(_dispatch_source_type_signal)
                    as dispatch2::dispatch_source_type_t,
                signal as usize,
                0,
                Some(dispatch2::DispatchQueue::main()),
            )
        };
        let status_path = status_path.clone();
        let block = RcBlock::new(move || {
            let marker = MainThreadMarker::new().expect("helper visibility runs on main thread");
            let application = NSApplication::sharedApplication(marker);
            let window = unsafe { &*(window_address as *const NSWindow) };
            if hidden {
                // Hide the *application*, not just this window. Restore's
                // leave-alone boundary is the application's own hidden state
                // (`LiveWindow::is_hidden` reads `NSRunningApplication`); a
                // window that is merely ordered out is indistinguishable from
                // Slat's own parked window, and restoring it is exactly what
                // the product is supposed to do.
                application.hide(None);
                let _ = fs::write(
                    &status_path,
                    format!("app-hidden visible:{}\n", window.isVisible()),
                );
            } else {
                application.unhide(None);
                window.orderFrontRegardless();
                let _ = fs::write(
                    &status_path,
                    format!("app-shown visible:{}\n", window.isVisible()),
                );
            }
        });
        unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&block)) };
        source.resume();
        sources.push(source);
    }
    sources
}

pub(crate) fn wait_for_ax_window_id(
    pid: slat_platform_api::legacy::ProcessId,
    window_id: WindowId,
) -> Result<bool, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if SystemWindowObserver::verify_window_id(pid, window_id)
            .map_err(|error| ProbeFailure::Failed(format!("AX↔CGWindowID lookup: {error}")))?
        {
            return Ok(true);
        }
        if CFRunLoop::current().is_some() {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        } else {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(false)
}
