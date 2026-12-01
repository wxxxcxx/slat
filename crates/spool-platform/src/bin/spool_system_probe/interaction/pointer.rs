use super::real_daemon::probe_real_daemon_interactions;
use crate::focus_floating_probes::live_frame;
use crate::*;
use spool_domain::WindowId;

static POINTER_SEQUENCE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn fact_kind(change: &WindowFactChange) -> &'static str {
    match change {
        WindowFactChange::Appeared(_) => "appeared",
        WindowFactChange::Moved(_) => "moved",
        WindowFactChange::Resized(_) => "resized",
        WindowFactChange::Minimized(_) => "minimized",
        WindowFactChange::Restored(_) => "restored",
        WindowFactChange::Vanished(_) => "vanished",
    }
}

pub(crate) fn probe_mouse_monitors(
    desktop: &SystemDesktop,
    marker: MainThreadMarker,
    helper_window: WindowId,
    helper_pid: spool_domain::ProcessId,
    events: &Arc<Mutex<Vec<PointerEvent>>>,
) -> Result<(), ProbeFailure> {
    // The WindowServer bounds answer without waiting for the shared AX
    // snapshot generation, which the probe's own fixture keeps invalidating;
    // a listed window whose application will not answer is UNVERIFIED, not a
    // failure.
    let helper_frame = live_frame(desktop, helper_window, "mouse probe helper")?;
    let helper_point = Point::new(
        helper_frame.origin.x + helper_frame.size.width / 2.0,
        helper_frame.origin.y + helper_frame.size.height / 2.0,
    );

    // Shared probe seam: empty activation options, no all-windows request
    // (ADR-0026). Only the helper app gains focus.
    let _ = desktop.activate_application(helper_pid);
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

    // Shared probe seam: empty activation options, no all-windows request
    // (ADR-0026).
    let _ = desktop.activate_application(helper_pid);
    pump_main_loop(Duration::from_millis(150));
    Ok(())
}

pub(super) fn post_mouse_event(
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

pub(crate) fn post_mouse_pair_async(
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

pub(crate) fn pump_main_loop(duration: Duration) {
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

pub(crate) fn probe_interactive_latency(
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
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root, false)
}

/// `RM-INPUT-001`: prove ordinary native titlebar and content drags stay
/// application/macOS input. A held drag through another Slot creates no Slot
/// Drag snapshot or feedback, leaves the Window Chain and Slot Profile alone,
/// and never performs an interactive layout; no daemon-owned normal or
/// floating overlay appears over the pass-through target.

pub(crate) fn center(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

/// A point on the native titlebar that stays clear of the traffic lights and
/// of the Spool-owned Slot Drag Handle, which hangs on the focused tiled
/// Slot's trailing edge just below its top edge.
pub(crate) fn titlebar_point(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width * 0.3,
        rect.origin.y + rect.size.height.min(20.0) / 2.0,
    )
}

pub(super) fn post_mouse_sequence(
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

pub(crate) fn post_mouse_drag_hold_async(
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
