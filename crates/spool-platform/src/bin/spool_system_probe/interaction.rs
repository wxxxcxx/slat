use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use spool_domain::{ProcessId, WindowLayer};

static POINTER_SEQUENCE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn fact_kind(change: &WindowFactChange) -> &'static str {
    match change {
        WindowFactChange::Appeared(_) => "appeared",
        WindowFactChange::Moved(_) => "moved",
        WindowFactChange::Resized(_) => "resized",
        WindowFactChange::Minimized(_) => "minimized",
        WindowFactChange::Restored(_) => "restored",
        WindowFactChange::Vanished(_) => "vanished",
    }
}

pub(super) fn probe_mouse_monitors(
    desktop: &SystemDesktop,
    marker: MainThreadMarker,
    helper_window: WindowId,
    helper_pid: spool_domain::ProcessId,
    events: &Arc<Mutex<Vec<PointerEvent>>>,
) -> Result<(), ProbeFailure> {
    let helper_frame = desktop
        .live_window(helper_window)
        .map_err(|error| ProbeFailure::Failed(format!("mouse probe helper frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("mouse probe helper frame was unreadable".into()))?;
    let helper_point = Point::new(
        helper_frame.origin.x + helper_frame.size.width / 2.0,
        helper_frame.origin.y + helper_frame.size.height / 2.0,
    );

    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(150));
    let before_global = events.lock().expect("pointer event lock").len();
    let global_poster = post_mouse_pair_async(helper_point, CGEventFlags::MaskAlternate);
    let global_wait = wait_for_pointer_event(events, before_global, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Global,
                ..
            }
        )
    });
    let _ = global_poster.join();
    global_wait?;
    wait_for_pointer_event(events, before_global, |event| {
        matches!(
            event,
            PointerEvent::MouseUp {
                origin: PointerOrigin::Global,
                ..
            }
        )
    })?;
    let global_down = events.lock().expect("pointer event lock")[before_global..]
        .iter()
        .find_map(|event| match event {
            PointerEvent::MouseDown {
                modifiers,
                origin: PointerOrigin::Global,
                ..
            } => Some(*modifiers),
            _ => None,
        })
        .ok_or_else(|| ProbeFailure::Failed("global mouse down event was not captured".into()))?;
    if global_down != spool_domain::KeyModifiers::OPTION {
        return Err(ProbeFailure::Failed(format!(
            "global mouse down lost event-time modifiers: {global_down}"
        )));
    }
    probe_log!("mouse_monitor=global down/up event_time_modifiers:option");

    let marker_app = NSApplication::sharedApplication(marker);
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(180.0, 180.0), NSSize::new(320.0, 220.0)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("Spool Ticket 21 Local Mouse Probe"));
    window.setLevel(NSNormalWindowLevel + 1);
    unsafe { window.setReleasedWhenClosed(false) };
    window.makeKeyAndOrderFront(None);
    window.orderFrontRegardless();
    #[allow(deprecated)]
    marker_app.activateIgnoringOtherApps(true);
    pump_main_loop(Duration::from_millis(200));
    let frame = window.frame();
    let primary = objc2_app_kit::NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame();
    let local_point = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        primary.origin.y + primary.size.height - (frame.origin.y + frame.size.height / 2.0),
    );
    let before_local = events.lock().expect("pointer event lock").len();
    let local_poster = post_mouse_pair_async(local_point, CGEventFlags::empty());
    wait_for_pointer_event(events, before_local, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Local,
                ..
            }
        )
    })?;
    let _ = local_poster.join();
    wait_for_pointer_event(events, before_local, |event| {
        matches!(
            event,
            PointerEvent::MouseUp {
                origin: PointerOrigin::Local,
                ..
            }
        )
    })?;
    window.close();
    probe_log!("mouse_monitor=local down/up");

    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(150));
    Ok(())
}

fn post_mouse_event(
    event_type: CGEventType,
    point: Point,
    flags: CGEventFlags,
) -> Result<(), ProbeFailure> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .ok_or_else(|| ProbeFailure::Failed("could not create CGEventSource".into()))?;
    let event = CGEvent::new_mouse_event(
        Some(&source),
        event_type,
        CGPoint::new(point.x, point.y),
        CGMouseButton::Left,
    )
    .ok_or_else(|| ProbeFailure::Failed("could not create CG mouse event".into()))?;
    CGEvent::set_flags(Some(&event), flags);
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    Ok(())
}

pub(super) fn post_mouse_pair_async(
    point: Point,
    down_flags: CGEventFlags,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let _sequence = POINTER_SEQUENCE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, point, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(60));
        post_mouse_event(CGEventType::LeftMouseUp, point, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
    })
}

fn wait_for_pointer_event(
    events: &Arc<Mutex<Vec<PointerEvent>>>,
    start: usize,
    predicate: impl Fn(&PointerEvent) -> bool,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if events
            .lock()
            .expect("pointer event lock")
            .get(start..)
            .is_some_and(|events| events.iter().any(&predicate))
        {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(40));
    }
    Err(ProbeFailure::Failed(format!(
        "pointer event monitor timed out; captured {:?}",
        events
            .lock()
            .expect("pointer event lock")
            .get(start..)
            .unwrap_or_default()
    )))
}

pub(super) fn pump_main_loop(duration: Duration) {
    let deadline = Instant::now() + duration;
    let marker = MainThreadMarker::new().expect("main loop pump runs on AppKit main thread");
    let application = NSApplication::sharedApplication(marker);
    while Instant::now() < deadline {
        let until = NSDate::dateWithTimeIntervalSinceNow(0.02);
        if let Some(event) = application.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&until),
            unsafe { NSDefaultRunLoopMode },
            true,
        ) {
            application.sendEvent(&event);
        }
    }
}

pub(super) fn probe_interactive_latency(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "interactive latency probe needs three helper windows, got {window_ids:?}"
        )));
    }
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root)
}

fn probe_real_daemon_interactions(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    _pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("split-handle-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create handle daemon dir: {error}")))?;
    fs::write(probe_root.join("init.lua"), "keys = {}\n")
        .map_err(|error| ProbeFailure::Failed(format!("write handle daemon config: {error}")))?;
    let socket = probe_socket_path("split-handle");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    wait_for_live_socket(&socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));

    let daemon_pid = ProcessId(child.id() as i32);
    let read_handles = || -> Result<Vec<_>, ProbeFailure> {
        Ok(desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| ProbeFailure::Failed(format!("read daemon handle windows: {error}")))?
            .into_iter()
            .filter(|window| {
                let is_handle_shape = window.cg_bounds.is_some_and(|bounds| {
                    (bounds.size.width == 8.0 && bounds.size.height >= 32.0)
                        || (bounds.size.height == 8.0 && bounds.size.width >= 32.0)
                });
                window.pid == daemon_pid
                    && window.layer == WindowLayer::Floating
                    && window.is_on_screen
                    && is_handle_shape
            })
            .collect())
    };

    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;

    let mut verified = Vec::new();
    for vertical_split in [false, true] {
        let frame_deadline = Instant::now() + Duration::from_secs(5);
        let mut selected = None;
        while Instant::now() < frame_deadline {
            pump_main_loop(Duration::from_millis(100));
            selected = read_handles()?.into_iter().find_map(|window| {
                let bounds = window.cg_bounds?;
                let orientation_matches = if vertical_split {
                    bounds.size.height == 8.0 && bounds.size.width >= 32.0
                } else {
                    bounds.size.width == 8.0 && bounds.size.height >= 32.0
                };
                orientation_matches.then_some((window.id, bounds))
            });
            if selected.is_some() {
                break;
            }
        }
        let Some((handle_id, frame)) = selected else {
            continue;
        };
        let start = center(frame);
        let end = if vertical_split {
            Point::new(start.x, start.y + 80.0)
        } else {
            Point::new(start.x + 80.0, start.y)
        };
        let before = send_probe_rpc(
            &socket,
            r#"{"id":"handle-tree-before","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let before_ratios = tree_ratios(&before);
        if before_ratios.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "handle daemon tree had no ratios: {before}"
            )));
        }
        probe_log!(
            "real_daemon_handle_selection window:{} orientation:{} frame:{:?} start:{start:?}",
            handle_id.0,
            if vertical_split {
                "vertical"
            } else {
                "horizontal"
            },
            frame
        );

        post_mouse_sequence(start, end, end, CGEventFlags::empty())?;

        let moved_frame_deadline = Instant::now() + Duration::from_secs(1);
        let mut moved_frame = None;
        while Instant::now() < moved_frame_deadline {
            pump_main_loop(Duration::from_millis(25));
            moved_frame = read_handles()?
                .into_iter()
                .filter_map(|window| window.cg_bounds)
                .filter(|bounds| {
                    if vertical_split {
                        bounds.size.height == 8.0 && bounds.size.width >= 32.0
                    } else {
                        bounds.size.width == 8.0 && bounds.size.height >= 32.0
                    }
                })
                .map(center)
                .filter(|candidate| {
                    let distance = if vertical_split {
                        (candidate.y - end.y).abs()
                    } else {
                        (candidate.x - end.x).abs()
                    };
                    distance <= 20.0
                })
                .min_by(|candidate, other| {
                    let candidate_distance = if vertical_split {
                        (candidate.y - end.y).abs()
                    } else {
                        (candidate.x - end.x).abs()
                    };
                    let other_distance = if vertical_split {
                        (other.y - end.y).abs()
                    } else {
                        (other.x - end.x).abs()
                    };
                    candidate_distance.total_cmp(&other_distance)
                });
            if moved_frame.is_some() {
                break;
            }
        }
        let second_start = moved_frame.ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "handle did not move to its first drag destination: orientation={} start={start:?} end={end:?}",
                if vertical_split { "vertical" } else { "horizontal" }
            ))
        })?;
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
        let second_end = if vertical_split {
            Point::new(second_start.x, second_start.y + 80.0)
        } else {
            Point::new(second_start.x + 80.0, second_start.y)
        };
        let second_started = Instant::now();
        post_mouse_sequence(second_start, second_end, second_end, CGEventFlags::empty())?;
        let deadline = second_started + Duration::from_secs(3);
        let mut after_ratios = before_ratios.clone();
        let mut after = String::new();
        while Instant::now() < deadline {
            pump_main_loop(Duration::from_millis(50));
            after = send_probe_rpc(
                &socket,
                r#"{"id":"handle-tree-after","method":"tree"}"#,
                Duration::from_secs(5),
            )?;
            after_ratios = tree_ratios(&after);
            if ratios_changed(&before_ratios, &after_ratios) {
                break;
            }
        }
        let second_latency = second_started.elapsed();
        if !ratios_changed(&before_ratios, &after_ratios) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                "real daemon handle drag did not change ratio: orientation={} before={before_ratios:?} after={after_ratios:?}; before_tree={before}; after_tree={after}; daemon_log={daemon_log}",
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                }
            )));
        }
        let changed_ratio = before_ratios
            .iter()
            .zip(&after_ratios)
            .enumerate()
            .find(|(_, (before, after))| (*after - *before).abs() > 0.001)
            .map(|(index, (before, after))| (index, after - before));
        if !changed_ratio.is_some_and(|(_, delta)| delta > 0.06) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                "real daemon did not apply both consecutive handle drags: orientation={} first_start={start:?} first_end={end:?} second_start={second_start:?} second_end={second_end:?} changed_ratio={changed_ratio:?}; before_tree={before}; after_tree={after}; daemon_log={daemon_log}",
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                }
            )));
        }
        if second_latency > Duration::from_millis(500) {
            let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
            return Err(ProbeFailure::Failed(format!(
                "second handle drag was delayed: orientation={} latency={second_latency:?}; before_tree={before}; after_tree={after}; daemon_log={daemon_log}",
                if vertical_split {
                    "vertical"
                } else {
                    "horizontal"
                }
            )));
        }
        probe_log!(
            "real_daemon_split_handle_drag=pass window:{} orientation:{} consecutive:2 changed_ratio:{:?} latency:{second_latency:?} ratios:{before_ratios:?}->{after_ratios:?}",
            handle_id.0,
            if vertical_split {
                "vertical"
            } else {
                "horizontal"
            },
            changed_ratio
        );
        verified.push(if vertical_split {
            "vertical"
        } else {
            "horizontal"
        });
    }

    if !verified.contains(&"horizontal") || !verified.contains(&"vertical") {
        let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "real daemon handle probe did not verify both orientations: verified={verified:?}; daemon_log={daemon_log}"
        )));
    }

    pump_main_loop(Duration::from_millis(750));
    let before_drag = send_probe_rpc(
        &socket,
        r#"{"id":"native-drag-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let before_drag_windows = tree_window_ids(&before_drag);
    if before_drag_windows.len() != 3 {
        return Err(ProbeFailure::Failed(format!(
            "native drag fixture expected three leaves: {before_drag_windows:?}; tree={before_drag}"
        )));
    }
    let source_rect = desktop
        .live_window(before_drag_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("native drag source read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("native drag source frame unavailable".into()))?;
    let target_rect = desktop
        .live_window(before_drag_windows[1])
        .map_err(|error| ProbeFailure::Failed(format!("native drag target read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("native drag target frame unavailable".into()))?;
    let _ = post_mouse_sequence_async(
        titlebar_point(source_rect),
        center(target_rect),
        center(target_rect),
        CGEventFlags::empty(),
    )
    .join();
    pump_main_loop(Duration::from_millis(750));
    let after_drag = send_probe_rpc(
        &socket,
        r#"{"id":"native-drag-after","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let after_drag_windows = tree_window_ids(&after_drag);
    if after_drag_windows != before_drag_windows {
        return Err(ProbeFailure::Failed(format!(
            "native titlebar drag changed Window Chain order: before={before_drag_windows:?} after={after_drag_windows:?}; tree={after_drag}"
        )));
    }
    assert_no_daemon_overlay(desktop, daemon_pid, target_rect)?;
    probe_log!(
        "real_daemon_native_drag=pass modifiers:none tree_unchanged:true overlay:false order:{before_drag_windows:?}"
    );
    stop_probe_daemon(&socket, &mut child);
    Ok(())
}

pub(super) fn stop_probe_daemon(socket: &Path, child: &mut std::process::Child) {
    let _ = send_probe_rpc(
        socket,
        r#"{"id":"handle-daemon-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub(super) fn wait_for_daemon_responsive(
    socket: &Path,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    let mut consecutive = 0;
    let mut latencies = Vec::new();
    while Instant::now() < deadline {
        let started = Instant::now();
        let response = send_probe_rpc(
            socket,
            r#"{"id":"drag-responsiveness","method":"status"}"#,
            Duration::from_millis(500),
        );
        let elapsed = started.elapsed();
        if response.is_ok_and(|response| {
            response.contains(r#""success":true"#) && elapsed <= Duration::from_millis(75)
        }) {
            consecutive += 1;
            latencies.push(elapsed);
            if consecutive == 3 {
                let max_latency = latencies.iter().copied().max().unwrap_or_default();
                probe_log!("daemon_quiescent=pass probes:3 max_rpc_latency:{max_latency:?}");
                return Ok(());
            }
        } else {
            consecutive = 0;
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon did not become responsive within {timeout:?}"
    )))
}

fn current_tree(response: &str) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_str(response).ok()?;
    value
        .get("data")?
        .get("spaces")?
        .as_array()?
        .iter()
        .find(|space| space.get("current").and_then(serde_json::Value::as_bool) == Some(true))?
        .get("tree")
        .cloned()
}

fn tree_window_ids(response: &str) -> Vec<WindowId> {
    fn visit(value: &serde_json::Value, windows: &mut Vec<WindowId>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(window_id) = fields
                    .get("windowId")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|value| value.parse::<u32>().ok())
                    .map(WindowId)
                {
                    windows.push(window_id);
                }
                for value in fields.values() {
                    visit(value, windows);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    visit(value, windows);
                }
            }
            _ => {}
        }
    }
    let mut windows = Vec::new();
    if let Some(tree) = current_tree(response) {
        visit(&tree, &mut windows);
    }
    windows
}

fn tree_ratios(response: &str) -> Vec<f64> {
    fn visit(value: &serde_json::Value, ratios: &mut Vec<f64>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(values) = fields.get("ratios").and_then(serde_json::Value::as_array) {
                    ratios.extend(values.iter().filter_map(serde_json::Value::as_f64));
                }
                for value in fields.values() {
                    visit(value, ratios);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    visit(value, ratios);
                }
            }
            _ => {}
        }
    }
    let mut ratios = Vec::new();
    if let Ok(value) = serde_json::from_str(response) {
        visit(&value, &mut ratios);
    }
    ratios
}

fn ratios_changed(before: &[f64], after: &[f64]) -> bool {
    before.len() == after.len()
        && before
            .iter()
            .zip(after)
            .any(|(before, after)| (before - after).abs() > 0.001)
}

pub(super) fn center(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

pub(super) fn titlebar_point(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height.min(20.0) / 2.0,
    )
}

fn rect_close(actual: Rect, expected: Rect, tolerance: f64) -> bool {
    (actual.origin.x - expected.origin.x).abs() <= tolerance
        && (actual.origin.y - expected.origin.y).abs() <= tolerance
        && (actual.size.width - expected.size.width).abs() <= tolerance
        && (actual.size.height - expected.size.height).abs() <= tolerance
}

fn post_mouse_sequence(
    down: Point,
    dragged: Point,
    up: Point,
    down_flags: CGEventFlags,
) -> Result<(), ProbeFailure> {
    let _sequence = POINTER_SEQUENCE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    thread::sleep(Duration::from_millis(120));
    post_mouse_event(CGEventType::LeftMouseDown, down, down_flags)?;
    thread::sleep(Duration::from_millis(80));
    post_mouse_event(CGEventType::LeftMouseDragged, dragged, down_flags)?;
    thread::sleep(Duration::from_millis(80));
    post_mouse_event(CGEventType::LeftMouseUp, up, CGEventFlags::empty())
}

fn post_mouse_sequence_async(
    down: Point,
    dragged: Point,
    up: Point,
    down_flags: CGEventFlags,
) -> thread::JoinHandle<Instant> {
    thread::spawn(move || {
        let _sequence = POINTER_SEQUENCE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, down, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(120));
        const DRAG_STEPS: usize = 8;
        for step in 1..=DRAG_STEPS {
            let progress = step as f64 / DRAG_STEPS as f64;
            let point = Point::new(
                down.x + (dragged.x - down.x) * progress,
                down.y + (dragged.y - down.y) * progress,
            );
            post_mouse_event(CGEventType::LeftMouseDragged, point, down_flags)
                .expect("post asynchronous mouse drag step");
            thread::sleep(Duration::from_millis(20));
        }
        post_mouse_event(CGEventType::LeftMouseUp, up, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
        Instant::now()
    })
}

pub(super) fn post_mouse_drag_hold_async(
    down: Point,
    dragged: Point,
    up: Point,
    down_flags: CGEventFlags,
) -> (
    thread::JoinHandle<Instant>,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (dragged_tx, dragged_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let poster = thread::spawn(move || {
        let _sequence = POINTER_SEQUENCE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, down, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(120));
        const DRAG_STEPS: usize = 8;
        for step in 1..=DRAG_STEPS {
            let progress = step as f64 / DRAG_STEPS as f64;
            let point = Point::new(
                down.x + (dragged.x - down.x) * progress,
                down.y + (dragged.y - down.y) * progress,
            );
            post_mouse_event(CGEventType::LeftMouseDragged, point, down_flags)
                .expect("post asynchronous mouse drag step");
            thread::sleep(Duration::from_millis(20));
        }
        dragged_tx
            .send(())
            .expect("signal held asynchronous mouse drag");
        let mut heartbeat = 0usize;
        loop {
            match release_rx.recv_timeout(Duration::from_millis(30)) {
                Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Native drag and AX movement notifications can settle between the
                    // finite drag steps and mouse-up. Keep the held gesture live at the
                    // target so the probe observes the production overlay without
                    // shortening the latency measurement to a guessed sleep.
                    let offset = match heartbeat % 4 {
                        0 => (2.0, 0.0),
                        1 => (0.0, 2.0),
                        2 => (-2.0, 0.0),
                        _ => (0.0, -2.0),
                    };
                    heartbeat += 1;
                    post_mouse_event(
                        CGEventType::LeftMouseDragged,
                        Point::new(dragged.x + offset.0, dragged.y + offset.1),
                        down_flags,
                    )
                    .expect("post held asynchronous mouse drag heartbeat");
                }
            }
        }
        post_mouse_event(CGEventType::LeftMouseUp, up, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
        Instant::now()
    });
    (poster, dragged_rx, release_tx)
}

fn daemon_overlays_at(
    desktop: &SystemDesktop,
    daemon_pid: ProcessId,
    expected: Rect,
) -> Result<Vec<WindowId>, ProbeFailure> {
    Ok(desktop
        .windows(WindowFilterOptions::all(), None)
        .map_err(|error| ProbeFailure::Failed(format!("read daemon drag overlays: {error}")))?
        .into_iter()
        .filter(|window| {
            window.pid == daemon_pid
                && window.layer == WindowLayer::Floating
                && window.is_on_screen
                && window
                    .cg_bounds
                    .is_some_and(|bounds| rect_close(bounds, expected, 2.0))
        })
        .map(|window| window.id)
        .collect())
}

fn assert_no_daemon_overlay(
    desktop: &SystemDesktop,
    daemon_pid: ProcessId,
    unexpected_at: Rect,
) -> Result<(), ProbeFailure> {
    for _ in 0..12 {
        pump_main_loop(Duration::from_millis(25));
        let overlays = daemon_overlays_at(desktop, daemon_pid, unexpected_at)?;
        if !overlays.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "content drag unexpectedly exposed a daemon target overlay at {unexpected_at:?}: {overlays:?}"
            )));
        }
    }
    Ok(())
}
