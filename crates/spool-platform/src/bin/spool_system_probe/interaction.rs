use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use objc2_app_kit::NSScreen;
use spool_domain::{
    BackdropColor, BackdropSurface, BackdropSurfaceKey, ContainerId, ContainerNode, ContainerTree,
    InteractionPresentationSpec, InteractionPresenting, LayoutConfig, ProcessId,
    SlotDragHandlePlacement, SlotDragState, SpaceId, SplitHandlePlacement, SplitOrientation,
    WindowId, WindowLayer, WindowTileState, evaluate_window_state_with_frame,
};

static POINTER_SEQUENCE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// WindowServer applies an ordered-in panel and its private input shape on a
/// later run loop turn. A hit test issued in the same turn as `show_handles`
/// can still see the pre-commit frame, so the overlay contract polls with the
/// run loop pumped between attempts. Twenty 25 ms turns cover the commit
/// observed on real displays without a fixed sleep.
const OVERLAY_HIT_ATTEMPTS: usize = 20;
const OVERLAY_HIT_INTERVAL: Duration = Duration::from_millis(25);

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
    // The fixture just moved, resized, minimized and restored this helper, so
    // the published generation may not carry its current facts yet: the probe's
    // own observer invalidates the shared snapshot on every one of those facts,
    // and a fact read before the change is retired rather than passed off as
    // current. Retry across those transient generations with the same pumped
    // budget the other probe reads use; a frame that never settles still fails.
    let mut last_status = String::from("no read completed");
    let helper_frame = match retry_settled(
        LIVE_FRAME_ATTEMPTS,
        || match classify_frame_read(
            desktop
                .live_window(helper_window)
                .map(|window| window.and_then(|window| window.frame)),
        ) {
            FrameReadOutcome::Frame(frame) => Some(Ok(frame)),
            FrameReadOutcome::Transient(status) => {
                last_status = status;
                None
            }
            FrameReadOutcome::Permanent(error) => Some(Err(error)),
        },
        || pump_main_loop(LIVE_FRAME_INTERVAL),
    ) {
        Some(Ok(frame)) => frame,
        Some(Err(error)) => {
            return Err(ProbeFailure::Failed(format!(
                "mouse probe helper frame: {error}"
            )));
        }
        None => {
            let in_inventory = desktop
                .windows(spool_domain::WindowFilterOptions::all(), None)
                .map(|windows| windows.iter().any(|window| window.id == helper_window));
            let recent = desktop.recent_window_snapshot(helper_window);
            return Err(ProbeFailure::Failed(format!(
                "mouse probe helper frame stayed unreadable after {LIVE_FRAME_ATTEMPTS} \
                 pumped attempts; last read: {last_status}; in_inventory={in_inventory:?}; \
                 on_screen={:?}; facts_age={:?}",
                recent.as_ref().map(|fact| fact.is_on_screen),
                recent.as_ref().map(|fact| fact.facts_age)
            )));
        }
    };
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
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root, false)
}

/// `RM-INPUT-001`: prove ordinary native titlebar and content drags stay
/// application/macOS input. A held drag through another Slot creates no Slot
/// Drag snapshot or feedback, leaves the Window Chain and Slot Profile alone,
/// and never performs an interactive layout; no daemon-owned normal or
/// floating overlay appears over the pass-through target.
pub(super) fn probe_native_input_pass_through(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "native input probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("native-input-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create native input dir: {error}")))?;
    fs::write(probe_root.join("init.lua"), "keys = {}\n")
        .map_err(|error| ProbeFailure::Failed(format!("write native input config: {error}")))?;
    let socket = probe_socket_path("native-input");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    let probe_result =
        run_native_input_pass_through(desktop, window_ids, &probe_root, &socket, &mut child);
    stop_probe_daemon(&socket, &mut child);
    probe_result
}

fn run_native_input_pass_through(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    probe_root: &Path,
    socket: &Path,
    child: &mut std::process::Child,
) -> Result<(), ProbeFailure> {
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));
    let daemon_pid = ProcessId(child.id() as i32);
    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let tree = wait_for_stable_chain(socket, window_ids)?;
    let chain_before = tree_window_ids(&tree);
    if chain_before.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "native input fixture expected {} leaves, got {chain_before:?}; tree={tree}",
            window_ids.len()
        )));
    }
    let ratios_before = tree_ratios(&tree);
    let space = current_space_id(&tree)?;
    let profile_before = persisted_profile_ratios(probe_root, space)?;
    let source = focused_window_id(socket)?;
    let target = chain_before
        .iter()
        .copied()
        .find(|window_id| *window_id != source)
        .ok_or_else(|| ProbeFailure::Failed("native input fixture had no target Slot".into()))?;
    let source_frame = live_frame(desktop, source, "native source")?;
    let target_frame = live_frame(desktop, target, "native target")?;
    let log_path = probe_root.join("daemon.log");
    let log_offset = fs::metadata(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("stat native input log: {error}")))?
        .len() as usize;

    let starts = [
        ("titlebar", titlebar_point(source_frame)),
        ("content", center(source_frame)),
    ];
    let target_center = center(target_frame);
    for (label, start) in starts {
        let handle = slot_handle_rect_from_tree(desktop, &tree, source)?;
        if handle.contains(start) {
            return Err(ProbeFailure::Failed(format!(
                "native {label} start {start:?} landed on the Slot Drag Handle {handle:?}; the probe would not prove native pass-through"
            )));
        }
        let (poster, dragged_rx, release_tx) =
            post_mouse_drag_hold_async(start, target_center, target_center, CGEventFlags::empty());
        dragged_rx
            .recv_timeout(Duration::from_secs(4))
            .map_err(|error| {
                ProbeFailure::Failed(format!(
                    "native {label} drag never reached its target: {error}"
                ))
            })?;
        pump_main_loop(Duration::from_millis(150));
        let held_tree = send_probe_rpc(
            socket,
            r#"{"id":"native-input-held","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if tree_window_ids(&held_tree) != chain_before
            || ratios_changed(&ratios_before, &tree_ratios(&held_tree))
        {
            let _ = release_tx.send(());
            let _ = poster.join();
            return Err(ProbeFailure::Failed(format!(
                "native {label} drag changed the Window Chain or Slot Profile while held: before={chain_before:?} tree={held_tree}"
            )));
        }
        let _ = release_tx.send(());
        let released_at = poster
            .join()
            .map_err(|_| ProbeFailure::Failed(format!("native {label} drag poster panicked")))?;
        let settle_deadline = released_at + Duration::from_millis(700);
        while Instant::now() < settle_deadline {
            pump_main_loop(Duration::from_millis(50));
        }
        let after_tree = send_probe_rpc(
            socket,
            r#"{"id":"native-input-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if tree_window_ids(&after_tree) != chain_before
            || ratios_changed(&ratios_before, &tree_ratios(&after_tree))
        {
            return Err(ProbeFailure::Failed(format!(
                "native {label} drag changed the Window Chain or Slot Profile: before={chain_before:?} after_tree={after_tree}"
            )));
        }
        assert_no_probe_overlay(desktop, daemon_pid, target_center)?;
    }

    let focus_after = focused_window_id(socket)?;
    if focus_after != source {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through moved Spool focus to #{} instead of leaving #{}",
            focus_after.0, source.0
        )));
    }
    let profile_after = persisted_profile_ratios(probe_root, space)?;
    if profile_after != profile_before {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through changed the persisted Slot Profile: before={profile_before:?} after={profile_after:?}"
        )));
    }

    let appended = fs::read(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("read native input log: {error}")))?;
    let appended = appended.get(log_offset..).unwrap_or_default();
    let appended = String::from_utf8_lossy(appended);
    let layouts = appended
        .matches("\"message\":\"probe interactive layout\"")
        .count();
    if layouts != 0 {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through performed {layouts} interactive layouts; appended_log={appended}"
        )));
    }
    let unowned = appended
        .lines()
        .filter(|line| line.contains("\"message\":\"probe pointer event\""))
        .filter(|line| {
            line.contains("\"slot_drag_active\":\"true\"") || line.contains("\"active\":\"true\"")
        })
        .count();
    if unowned != 0 {
        return Err(ProbeFailure::Failed(format!(
            "native pass-through armed {unowned} Spool pointer interactions; appended_log={appended}"
        )));
    }
    probe_log!(
        "real_daemon_native_pass_through=pass source:{} target:{} titlebar:true content:true held_chain_unchanged:true tree_unchanged:true ratios_unchanged:true profile_unchanged:true interactive_layouts:0",
        source.0,
        target.0
    );
    Ok(())
}

/// Daemon-owned, visible non-normal windows containing `point`. Only the
/// probe's own unit test uses the inventory form now; real pass-through is
/// proved by the WindowServer hit test in `assert_no_probe_overlay`.
#[cfg(test)]
pub(super) fn daemon_overlays_at(
    windows: &[spool_domain::Window],
    daemon_pid: ProcessId,
    point: Point,
) -> Vec<WindowId> {
    windows
        .iter()
        .filter(|window| {
            window.pid == daemon_pid
                && window.layer != WindowLayer::Normal
                && window.is_on_screen
                && window
                    .cg_bounds
                    .is_some_and(|bounds| bounds.contains(point))
        })
        .map(|window| window.id)
        .collect()
}

/// What a WindowServer hit test plus its bounds inventory say about one point.
///
/// The identity question is deliberately separated from the two reads that
/// answer it, so the decision has a deterministic seam: AppKit names the
/// window that receives the mouse-down, CoreGraphics names its owner and
/// layer.
#[derive(Debug, Clone, PartialEq)]
enum OverlayHitVerdict {
    /// A window other than a daemon non-normal window receives the mouse-down.
    Clear { hit: WindowId },
    /// A daemon-owned non-normal window (the resident overlay or a stand-in)
    /// receives the mouse-down: the pass-through was intercepted.
    DaemonOverlay { window: Window },
    /// The WindowServer named no window at the point.
    NoHitTarget,
    /// The hit window number is absent from the inventory that was read.
    Unidentified { hit: isize },
}

/// Classify a WindowServer hit-test answer against the bounds inventory.
///
/// The resident overlay covers the whole display, so finding it in the
/// inventory proves nothing; only winning the hit test does. A hit the
/// inventory cannot identify is `Unidentified`, never `Clear`: the probe must
/// not pass because it failed to read its evidence.
fn classify_overlay_hit(
    hit: isize,
    windows: &[Window],
    daemon_pid: ProcessId,
) -> OverlayHitVerdict {
    if hit <= 0 {
        return OverlayHitVerdict::NoHitTarget;
    }
    let Some(window) = windows.iter().find(|window| window.id.0 as isize == hit) else {
        return OverlayHitVerdict::Unidentified { hit };
    };
    if window.pid == daemon_pid && window.layer != WindowLayer::Normal {
        OverlayHitVerdict::DaemonOverlay {
            window: window.clone(),
        }
    } else {
        OverlayHitVerdict::Clear { hit: window.id }
    }
}

/// Name why the overlay assertion never settled. An unreadable inventory is a
/// harness failure, not evidence of an overlay, and neither a missing hit
/// target nor an unidentifiable one is a pass.
fn unsettled_overlay_hit(outcome: &Result<OverlayHitVerdict, String>) -> String {
    match outcome {
        Err(error) => format!("the WindowServer window inventory was unreadable: {error}"),
        Ok(OverlayHitVerdict::NoHitTarget) => {
            "the WindowServer hit test named no window".to_string()
        }
        Ok(OverlayHitVerdict::Unidentified { hit }) => format!(
            "the WindowServer hit test named window #{hit}, which the window inventory did not contain"
        ),
        Ok(OverlayHitVerdict::Clear { hit }) => format!("window #{} won the hit test", hit.0),
        Ok(OverlayHitVerdict::DaemonOverlay { window }) => {
            format!("daemon window #{} won the hit test", window.id.0)
        }
    }
}

/// The WindowServer's own sports of hit test, the public proxy for "which
/// window receives this mouse-down". The resident overlay covers the whole
/// display, so its mere presence at `point` proves nothing; what must be true
/// is that it is not the hit target outside its handles.
///
/// The owner and layer of the hit window come from the CoreGraphics bounds
/// inventory, not the AX snapshot. Only id, pid and layer are needed, and the
/// preceding drag/swap changes exactly the windows the shared AX snapshot
/// describes while this probe's own observer retires its generation, so a
/// snapshot read here fails on evidence that CoreGraphics already has. A read
/// that cannot answer within the budget fails with its own message instead of
/// passing.
fn assert_no_probe_overlay(
    desktop: &SystemDesktop,
    daemon_pid: ProcessId,
    point: Point,
) -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("overlay hit test needs the main thread".into()))?;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;
    let appkit_point = NSPoint::new(point.x, primary_height - point.y);
    let mut last_outcome: Result<OverlayHitVerdict, String> = Ok(OverlayHitVerdict::NoHitTarget);
    for _ in 0..OVERLAY_HIT_ATTEMPTS {
        pump_main_loop(OVERLAY_HIT_INTERVAL);
        let hit =
            NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(appkit_point, 0, marker);
        last_outcome = desktop
            .window_bounds_inventory()
            .map(|windows| classify_overlay_hit(hit, &windows, daemon_pid))
            .map_err(|error| error.to_string());
        match &last_outcome {
            Ok(OverlayHitVerdict::Clear { .. }) => return Ok(()),
            Ok(OverlayHitVerdict::DaemonOverlay { window }) => {
                return Err(ProbeFailure::Failed(format!(
                    "a daemon window #{} (layer {:?}) won the hit test at {point:?}; a daemon overlay must not receive the mouse-down outside its handles",
                    window.id.0, window.layer
                )));
            }
            Ok(OverlayHitVerdict::NoHitTarget | OverlayHitVerdict::Unidentified { .. })
            | Err(_) => {}
        }
    }
    Err(ProbeFailure::Failed(format!(
        "overlay assertion did not settle at {point:?} after {OVERLAY_HIT_ATTEMPTS} pumped attempts: {}",
        unsettled_overlay_hit(&last_outcome)
    )))
}

pub(super) fn probe_split_handle_profile_lifecycle(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "split-handle profile probe needs three helper windows, got {window_ids:?}"
        )));
    }
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root, true)
}

/// The three resizable helper windows the Slot Drag fixture tiles.
///
/// The AppKit helper also creates a non-resizable "Fixed Floating Window" for
/// the floating-layer cases. That window has no `Resizable` style mask, so the
/// daemon classifies it `Floating` and it can never join the three-Slot Window
/// Chain the runbook's RM-INPUT-002 method describes. Passing it to the fixture
/// leaves a window that is always floating and can own focus, so the case can
/// never settle into one stable chain of three leaves.
const SLOT_DRAG_WINDOW_COUNT: usize = 3;

/// The helper window ids an RM-INPUT-002 fixture may manage, plus the ones the
/// runbook's three-Slot fixture deliberately leaves out.
#[derive(Debug)]
struct SlotDragFixture<'a> {
    tiled: &'a [WindowId],
    excluded: &'a [WindowId],
}

fn slot_drag_fixture(window_ids: &[WindowId]) -> Result<SlotDragFixture<'_>, ProbeFailure> {
    if window_ids.len() < SLOT_DRAG_WINDOW_COUNT {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag probe needs three tiled helper windows, got {window_ids:?}"
        )));
    }
    Ok(SlotDragFixture {
        tiled: &window_ids[..SLOT_DRAG_WINDOW_COUNT],
        excluded: &window_ids[SLOT_DRAG_WINDOW_COUNT..],
    })
}

/// `RM-INPUT-002`: prove the real production daemon swaps exactly the source
/// and target Slot contents from the Slot Drag Handle, keeps focus on the
/// source WindowID and the Slot Profile unchanged, and performs exactly one
/// interactive layout. Every missing fact is a failure, never a pass.
pub(super) fn probe_slot_drag_swap(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let fixture = slot_drag_fixture(window_ids)?;
    let window_ids = fixture.tiled;
    if !fixture.excluded.is_empty() {
        probe_log!(
            "real_daemon_slot_drag_fixture tiled:{window_ids:?} excluded:{:?} reason:the trailing helper window is the Fixed Floating Window (no Resizable style mask), so the daemon classifies it Floating and it never joins the three-Slot Window Chain",
            fixture.excluded
        );
    }
    verify_interaction_overlay_contract()?;
    verify_slot_drag_backdrop_contract()?;
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("slot-drag-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag daemon dir: {error}")))?;
    fs::write(probe_root.join("init.lua"), "keys = {}\n")
        .map_err(|error| ProbeFailure::Failed(format!("write Slot Drag daemon config: {error}")))?;
    let socket = probe_socket_path("slot-drag");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
    let probe_result = run_slot_drag_swap(desktop, window_ids, &probe_root, &socket, &mut child);
    stop_probe_daemon(&socket, &mut child);
    probe_result
}

fn run_slot_drag_swap(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    probe_root: &Path,
    socket: &Path,
    child: &mut std::process::Child,
) -> Result<(), ProbeFailure> {
    wait_for_live_socket(socket, Duration::from_secs(5))?;
    wait_for_log_stage(
        &probe_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(5),
    )?;
    pump_main_loop(Duration::from_millis(350));
    let daemon_pid = ProcessId(child.id() as i32);
    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;

    // The helper moves, resizes, minimizes, restores, hides, and unhides its
    // first window during its first ~3.1s. Wait for two identical daemon
    // snapshots so the drag starts from settled topology rather than racing a
    // scheduled helper animation.
    wait_for_stable_chain(socket, window_ids)?;
    let profile_seeded = send_probe_rpc(
        socket,
        r#"{"id":"slot-drag-profile-seed","method":"layout","params":{"operation":"profileSet","slot":"0","ratio":"0.37"}}"#,
        Duration::from_secs(5),
    )?;
    if !profile_applied(&profile_seeded) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag probe could not seed a persisted Slot Profile: {profile_seeded}"
        )));
    }
    let tree = wait_for_stable_chain(socket, window_ids)?;
    let chain_before = tree_window_ids(&tree);
    if chain_before.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag fixture expected {} leaves, got {chain_before:?}; tree={tree}",
            window_ids.len()
        )));
    }
    let source = focused_window_id(socket)?;
    let source_index = chain_before
        .iter()
        .position(|window_id| *window_id == source)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "focused WindowID #{} was absent from the Window Chain {chain_before:?}",
                source.0
            ))
        })?;
    let target_index = (0..chain_before.len())
        .find(|index| *index != source_index)
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag fixture had no target Slot".into()))?;
    let target = chain_before[target_index];

    let slots = observe_slot_states(desktop, &tree, &chain_before)?;
    probe_log!(
        "real_daemon_slot_drag_slots {}",
        describe_slots(&slots, source, source_index)
    );
    let degraded = slots
        .iter()
        .filter(|slot| !slot.is_real())
        .collect::<Vec<_>>();
    if !degraded.is_empty() {
        let names = degraded
            .iter()
            .map(|slot| {
                format!(
                    "Slot {} (window #{}, height {:.1}, state {})",
                    slot.slot,
                    slot.window.0,
                    slot.slot_rect.size.height,
                    slot.state_label()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag fixture precondition failed: {names} cannot host its real window, so this is not the three-real-Slot chain RM-INPUT-002 describes; focus #{} sits in Slot {}; all Slots: {}",
            source.0,
            source_index,
            describe_slots(&slots, source, source_index)
        )));
    }

    let handle_rect = slot_handle_rect_from_tree(desktop, &tree, source)?;
    let source_frame = live_frame(desktop, source, "source")?;
    if !source_frame.contains(center(handle_rect)) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag Handle {:?} was not inside the focused Slot #{}(frame {:?})",
            handle_rect, source.0, source_frame
        )));
    }
    let target_frame = live_frame(desktop, target, "target")?;

    let ratios_before = tree_ratios(&tree);
    let space = current_space_id(&tree)?;
    let profile_before = persisted_profile_ratios(probe_root, space)?;
    let log_path = probe_root.join("daemon.log");
    let log_offset = fs::metadata(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("stat Slot Drag daemon log: {error}")))?
        .len() as usize;

    let handle_center = center(handle_rect);
    let target_center = center(target_frame);
    probe_log!(
        "real_daemon_slot_drag_start source:{} target:{} handle:{:?} handle_center:{handle_center:?} target_center:{target_center:?}",
        source.0,
        target.0,
        handle_rect
    );
    post_mouse_sequence(
        handle_center,
        target_center,
        target_center,
        CGEventFlags::empty(),
    )?;

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut after_tree = String::new();
    let mut chain_after = Vec::new();
    let mut swapped = false;
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(50));
        after_tree = send_probe_rpc(
            socket,
            r#"{"id":"slot-drag-tree-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        chain_after = tree_window_ids(&after_tree);
        swapped = chain_after.get(source_index) == Some(&target)
            && chain_after.get(target_index) == Some(&source);
        if swapped {
            break;
        }
    }
    let daemon_log = fs::read_to_string(&log_path).unwrap_or_default();
    if !swapped {
        return Err(ProbeFailure::Failed(format!(
            "real daemon did not swap source #{} with target #{} from the Slot Drag Handle: before={chain_before:?} after={chain_after:?}; tree={after_tree}; daemon_log={daemon_log}",
            source.0, target.0
        )));
    }
    if chain_after.len() != chain_before.len()
        || chain_after
            .iter()
            .zip(&chain_before)
            .enumerate()
            .any(|(index, (after, before))| {
                index != source_index && index != target_index && after != before
            })
    {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag changed Window Chain members outside the source/target Slots: before={chain_before:?} after={chain_after:?}"
        )));
    }

    pump_main_loop(Duration::from_millis(300));
    wait_for_daemon_responsive(socket, Duration::from_secs(5))?;
    let focus_after = focused_window_id(socket)?;
    if focus_after != source {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag moved focus to #{} instead of keeping the dragged source #{}",
            focus_after.0, source.0
        )));
    }
    let ratios_after = tree_ratios(&after_tree);
    if ratios_changed(&ratios_before, &ratios_after) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag changed Slot Profile geometry: before={ratios_before:?} after={ratios_after:?}; tree={after_tree}"
        )));
    }
    let profile_after = persisted_profile_ratios(probe_root, space)?;
    if profile_after != profile_before {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag changed the persisted Slot Profile: before={profile_before:?} after={profile_after:?}"
        )));
    }

    let appended = fs::read(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("read Slot Drag daemon log: {error}")))?;
    let appended = appended.get(log_offset..).unwrap_or_default();
    let appended = String::from_utf8_lossy(appended);
    let layouts = appended
        .matches("\"message\":\"probe interactive layout\"")
        .count();
    if layouts != 1 {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag commit performed {layouts} interactive layouts instead of exactly one; appended_log={appended}"
        )));
    }
    let written = appended
        .lines()
        .filter(|line| line.contains("\"message\":\"probe interactive layout\""))
        .filter_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()?
                .get("fields")?
                .get("written")?
                .as_str()?
                .parse::<usize>()
                .ok()
        })
        .next()
        .unwrap_or(0);
    if written != 2 {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag commit wrote {written} windows instead of only the source and target; appended_log={appended}"
        )));
    }
    let pointer_events = appended
        .matches("\"message\":\"probe pointer event\"")
        .count();
    if pointer_events < 3 {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag probe observed {pointer_events} daemon pointer events instead of down/drag/up; appended_log={appended}"
        )));
    }
    assert_no_probe_overlay(desktop, daemon_pid, target_center)?;
    probe_log!(
        "real_daemon_slot_drag=pass source:{} target:{} focus:{} ratios_unchanged:true profile_unchanged:true interactive_layouts:{layouts} written:{written} pointer_events:{pointer_events}",
        source.0,
        target.0,
        focus_after.0
    );
    Ok(())
}

/// Wait until two consecutive daemon tree reads agree on the Window Chain and
/// Slot Profile ratios, so a drag cannot race a pending reconcile or the
/// helper fixture's own scheduled window animation.
fn wait_for_stable_chain(socket: &Path, window_ids: &[WindowId]) -> Result<String, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut previous: Option<(Vec<WindowId>, Vec<f64>)> = None;
    let mut last = String::new();
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(200));
        last = send_probe_rpc(
            socket,
            r#"{"id":"slot-drag-tree-stable","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let snapshot = (tree_window_ids(&last), tree_ratios(&last));
        if snapshot.0.len() == window_ids.len() {
            if previous.as_ref() == Some(&snapshot) {
                return Ok(last);
            }
            previous = Some(snapshot);
        } else {
            previous = None;
        }
    }
    Err(ProbeFailure::Failed(format!(
        "real daemon never settled {} helper windows into one stable Window Chain: tree={last}",
        window_ids.len()
    )))
}

fn focused_window_id(socket: &Path) -> Result<WindowId, ProbeFailure> {
    let status = send_probe_rpc(
        socket,
        r#"{"id":"slot-drag-status","method":"status"}"#,
        Duration::from_secs(5),
    )?;
    let value: serde_json::Value = serde_json::from_str(&status)
        .map_err(|error| ProbeFailure::Failed(format!("decode Slot Drag status: {error}")))?;
    value
        .get("data")
        .and_then(|data| data.get("focusedWindowID"))
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<u32>().ok())
        .map(WindowId)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "Slot Drag status had no tiled focused WindowID; status={status}"
            ))
        })
}

fn live_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    label: &str,
) -> Result<Rect, ProbeFailure> {
    read_live_frame(
        window_id,
        label,
        || {
            desktop
                .live_window(window_id)
                .map(|window| window.and_then(|window| window.frame))
        },
        || pump_main_loop(LIVE_FRAME_INTERVAL),
    )
}

/// A live frame read can land on an AX snapshot generation that is still
/// warming or was just invalidated: the probe's own window observer
/// invalidates the shared snapshot on every fact change, and a full capture
/// can outlast a single daemon ensure wait. Twenty pumped turns of 100 ms bound
/// the retry without a fixed sleep and without weakening the assertion: a
/// frame that never becomes readable still fails the case.
const LIVE_FRAME_ATTEMPTS: usize = 20;
const LIVE_FRAME_INTERVAL: Duration = Duration::from_millis(100);

/// Constraint reads share the live frame's warming-snapshot budget.
const SLOT_LIMIT_ATTEMPTS: usize = 20;
const SLOT_LIMIT_INTERVAL: Duration = Duration::from_millis(100);

/// One live frame read's outcome, split from the retry loop so the
/// transient-versus-permanent policy is testable without a real desktop.
#[derive(Debug, Clone, PartialEq)]
enum FrameReadOutcome {
    Frame(Rect),
    Transient(String),
    Permanent(String),
}

fn classify_frame_read(read: Result<Option<Rect>, ReadError>) -> FrameReadOutcome {
    match read {
        Ok(Some(frame)) => FrameReadOutcome::Frame(frame),
        // A window missing from the published generation, or one whose AX
        // facts carried no frame, is a generation that has not caught up with
        // the Window Chain yet; the daemon tree already named the window, so
        // this is not proof it vanished.
        Ok(None) => FrameReadOutcome::Transient("no AX frame for the window".into()),
        Err(ReadError::Unavailable(reason)) => FrameReadOutcome::Transient(reason),
        // A per-generation AX timeout is a missing fact the next generation
        // retries; it is not proof the window is unreadable for good.
        Err(ReadError::Timeout(reason)) => FrameReadOutcome::Transient(reason),
        Err(error) => FrameReadOutcome::Permanent(error.to_string()),
    }
}

/// Read one live frame with a bounded retry over transient AX generations.
///
/// Only `Unavailable` (`warming` / `invalidated`) and a generation that has not
/// recorded the frame yet are retried; a denied or platform read fails at once.
/// The wait pumps the main loop so the snapshot worker can publish, and an
/// exhausted budget reports the last state the read observed.
fn read_live_frame(
    window_id: WindowId,
    label: &str,
    mut read: impl FnMut() -> Result<Option<Rect>, ReadError>,
    wait: impl FnMut(),
) -> Result<Rect, ProbeFailure> {
    let mut last_status = String::from("no read completed");
    let settled = retry_settled(
        LIVE_FRAME_ATTEMPTS,
        || match classify_frame_read(read()) {
            FrameReadOutcome::Frame(frame) => Some(Ok(frame)),
            FrameReadOutcome::Transient(status) => {
                last_status = status;
                None
            }
            FrameReadOutcome::Permanent(error) => Some(Err(error)),
        },
        wait,
    );
    match settled {
        Some(Ok(frame)) => Ok(frame),
        Some(Err(error)) => Err(ProbeFailure::Failed(format!(
            "Slot Drag {label} frame read: {error}"
        ))),
        None => Err(ProbeFailure::Failed(format!(
            "Slot Drag {label} #{} frame stayed unreadable after {LIVE_FRAME_ATTEMPTS} pumped attempts; last read: {last_status}",
            window_id.0
        ))),
    }
}

/// One Slot of the fixture's Window Chain, as production layout selects it.
#[derive(Debug)]
struct SlotObservation {
    slot: usize,
    window: WindowId,
    slot_rect: Rect,
    live_frame: Option<Rect>,
    state: Option<WindowTileState>,
}

impl SlotObservation {
    fn state_label(&self) -> &'static str {
        self.state
            .as_ref()
            .map_or("unreadable limits", |state| state.label())
    }

    fn is_real(&self) -> bool {
        matches!(self.state, Some(WindowTileState::Normal { .. }))
    }
}

/// Reports every Slot's frame and height, plus whether production layout would
/// host a real window or a `SnapshotProxy` there. A degraded Slot parks its
/// real window offscreen, so the Slot Drag Handle would land outside the window
/// the pointer can reach; the probe checks that precondition before the drag
/// instead of reporting it later as an unexplained missing hit test.
fn observe_slot_states(
    desktop: &SystemDesktop,
    tree_response: &str,
    chain: &[WindowId],
) -> Result<Vec<SlotObservation>, ProbeFailure> {
    let (_, tree) = container_tree_from_response(tree_response)?;
    let screen = display_for_tree(desktop, &tree)?.visible_frame;
    let layouts = tree.compute_layout(screen);
    let config = LayoutConfig::default();
    let mut slots = Vec::with_capacity(chain.len());
    for (slot, window_id) in chain.iter().enumerate() {
        let Some((node_id, _)) = tree.find_leaf(*window_id) else {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag tree had no leaf for Window Chain member #{}",
                window_id.0
            )));
        };
        let Some(slot_rect) = layouts.get(&node_id).copied() else {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag tree computed no Slot rect for #{}; tree={tree_response}",
                window_id.0
            )));
        };
        let live_frame = desktop
            .live_window(*window_id)
            .ok()
            .flatten()
            .and_then(|window| window.frame);
        let state = read_slot_state(desktop, *window_id, live_frame, slot_rect, screen, &config);
        slots.push(SlotObservation {
            slot,
            window: *window_id,
            slot_rect,
            live_frame,
            state,
        });
    }
    Ok(slots)
}

/// Production layout selection for one Slot, retried across the same warming
/// AX generations as [`live_frame`]: the probe's own window observer
/// invalidates the shared snapshot on every fact change, so a single constraint
/// read can fail transiently. Twenty pumped turns of 100 ms are the existing
/// probe budget; a constraint that never becomes readable stays `None` and
/// fails the fixture precondition instead of being treated as unconstrained.
fn read_slot_state(
    desktop: &SystemDesktop,
    window_id: WindowId,
    live_frame: Option<Rect>,
    slot_rect: Rect,
    screen: Rect,
    config: &LayoutConfig,
) -> Option<WindowTileState> {
    let mut last_error = None;
    for attempt in 0..SLOT_LIMIT_ATTEMPTS {
        match desktop.size_limits(window_id) {
            Ok(limits) => {
                return Some(evaluate_window_state_with_frame(
                    limits, live_frame, slot_rect, screen, config,
                ));
            }
            Err(error) => last_error = Some(error),
        }
        if attempt + 1 < SLOT_LIMIT_ATTEMPTS {
            pump_main_loop(SLOT_LIMIT_INTERVAL);
        }
    }
    probe_log!(
        "real_daemon_slot_drag_slot_limits_unreadable window:{} after:{SLOT_LIMIT_ATTEMPTS} pumped attempts reason:{}",
        window_id.0,
        last_error.map_or_else(|| "unknown".to_string(), |error| error.to_string())
    );
    None
}

fn describe_slots(slots: &[SlotObservation], focus: WindowId, focus_slot: usize) -> String {
    let rows = slots
        .iter()
        .map(|slot| {
            let live = slot.live_frame.map_or_else(
                || "unreadable".to_string(),
                |frame| {
                    format!(
                        "{:.1},{:.1} {:.1}x{:.1}",
                        frame.origin.x, frame.origin.y, frame.size.width, frame.size.height
                    )
                },
            );
            format!(
                "slot:{} window:{} height:{:.1} rect:{:.1},{:.1} {:.1}x{:.1} live:{live} state:{}",
                slot.slot,
                slot.window.0,
                slot.slot_rect.size.height,
                slot.slot_rect.origin.x,
                slot.slot_rect.origin.y,
                slot.slot_rect.size.width,
                slot.slot_rect.size.height,
                slot.state_label()
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    format!("focus:{} focus_slot:{focus_slot} {rows}", focus.0)
}

/// The Slot Drag Handle is now a layer inside the daemon's overlay, so it has
/// no window size to discover. Rebuild the same inputs the daemon used: the
/// current space tree, the focused tiled WindowID and the owner display's
/// visible frame.
fn slot_handle_rect_from_tree(
    desktop: &SystemDesktop,
    tree_response: &str,
    focused: WindowId,
) -> Result<Rect, ProbeFailure> {
    let (space, tree) = container_tree_from_response(tree_response)?;
    let display = display_for_tree(desktop, &tree)?;
    SlotDragState::handle_placement(
        space,
        &tree,
        spool_domain::FocusOwner::Tiling(focused),
        display.visible_frame,
        InteractionPresentationSpec::default(),
    )
    .map(|handle| handle.handle_rect)
    .ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "Slot Drag tree produced no handle for focused #{}",
            focused.0
        ))
    })
}

fn split_handle_placements_from_tree(
    desktop: &SystemDesktop,
    tree_response: &str,
) -> Result<Vec<SplitHandlePlacement>, ProbeFailure> {
    let (_, tree) = container_tree_from_response(tree_response)?;
    let display = display_for_tree(desktop, &tree)?;
    Ok(spool_domain::split_handle_placements(
        &tree,
        display.visible_frame,
    ))
}

fn container_tree_from_response(
    tree_response: &str,
) -> Result<(SpaceId, ContainerTree), ProbeFailure> {
    let value: serde_json::Value = serde_json::from_str(tree_response)
        .map_err(|error| ProbeFailure::Failed(format!("decode Slot Drag tree: {error}")))?;
    let current = value
        .get("data")
        .and_then(|data| data.get("spaces"))
        .and_then(serde_json::Value::as_array)
        .and_then(|spaces| {
            spaces.iter().find(|space| {
                space.get("current").and_then(serde_json::Value::as_bool) == Some(true)
            })
        })
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag tree had no current Space".into()))?;
    let space = current
        .get("spaceId")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<u64>().ok())
        .map(SpaceId)
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag tree had no SpaceId".into()))?;
    let root = current
        .get("tree")
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag current Space had no tree".into()))?;
    let root = parse_container_node(root)?;
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root));
    Ok((space, tree))
}

/// The visible frame the daemon used for this tree: the display holding the
/// first live chain window.
fn display_for_tree(
    desktop: &SystemDesktop,
    tree: &ContainerTree,
) -> Result<spool_domain::DisplayInfo, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("Slot Drag displays: {error}")))?;
    let frame = tree.all_window_ids().into_iter().find_map(|window| {
        desktop
            .live_window(window)
            .ok()
            .flatten()
            .and_then(|window| window.frame)
    });
    if let Some(frame) = frame
        && let Some(display) = displays
            .iter()
            .find(|display| display.frame.contains_rect(frame))
    {
        return Ok(display.clone());
    }
    displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .cloned()
        .ok_or_else(|| ProbeFailure::Failed("Slot Drag probe had no display".into()))
}

fn parse_container_node(value: &serde_json::Value) -> Result<ContainerNode, ProbeFailure> {
    let id = value
        .get("containerId")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.parse::<ContainerId>().ok())
        .and_then(|id| match id {
            ContainerId::Tiling(node) => Some(node),
            ContainerId::Floating(_) => None,
        })
        .ok_or_else(|| {
            ProbeFailure::Failed("Slot Drag tree node had no tiling ContainerID".into())
        })?;
    match value.get("kind").and_then(serde_json::Value::as_str) {
        Some("leaf") => {
            let window = value
                .get("windowId")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| value.parse::<u32>().ok())
                .map(WindowId)
                .ok_or_else(|| ProbeFailure::Failed("Slot Drag leaf had no WindowId".into()))?;
            Ok(ContainerNode::leaf(id, window))
        }
        Some("split") => {
            let orientation = match value.get("orientation").and_then(serde_json::Value::as_str) {
                Some("horizontal") => SplitOrientation::Horizontal,
                Some("vertical") => SplitOrientation::Vertical,
                _ => {
                    return Err(ProbeFailure::Failed(
                        "Slot Drag split had no orientation".into(),
                    ));
                }
            };
            let ratios = value
                .get("ratios")
                .and_then(serde_json::Value::as_array)
                .map(|ratios| {
                    ratios
                        .iter()
                        .filter_map(serde_json::Value::as_f64)
                        .collect()
                })
                .unwrap_or_default();
            let children = value
                .get("children")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| ProbeFailure::Failed("Slot Drag split had no children".into()))?
                .iter()
                .map(parse_container_node)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ContainerNode::split(
                id,
                orientation,
                children,
                Some(ratios),
            ))
        }
        _ => Err(ProbeFailure::Failed(
            "Slot Drag tree node had no kind".into(),
        )),
    }
}

/// The window a WindowServer hit test must report for one probe point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectedHit {
    /// A point inside the overlay's input shape: the overlay itself wins.
    Overlay,
    /// A point outside the shape: any window but the overlay wins.
    AnythingElse,
}

/// Whether `hit` already reflects the committed input shape.
fn hit_is_settled(window_number: isize, expected: ExpectedHit, hit: isize) -> bool {
    match expected {
        ExpectedHit::Overlay => hit == window_number,
        ExpectedHit::AnythingElse => hit != window_number,
    }
}

/// Whether WindowServer has committed the overlay state the probe installed:
/// the overlay is not reported off screen, and the hit test agrees with the
/// expected shape.
///
/// `windowserver_is_onscreen` is `None` while the window is absent from the
/// CoreGraphics list or unreadable; only an explicit `false` blocks the read.
fn overlay_read_settled(
    window_number: isize,
    expected: ExpectedHit,
    windowserver_is_onscreen: Option<bool>,
    hit: isize,
) -> bool {
    windowserver_is_onscreen != Some(false) && hit_is_settled(window_number, expected, hit)
}

/// Poll until `poll` reports a settled observation, calling `wait` between
/// attempts. Returns `None` when the bounded budget runs out.
pub(super) fn retry_settled<T>(
    attempts: usize,
    mut poll: impl FnMut() -> Option<T>,
    mut wait: impl FnMut(),
) -> Option<T> {
    for attempt in 0..attempts {
        if let Some(settled) = poll() {
            return Some(settled);
        }
        if attempt + 1 < attempts {
            wait();
        }
    }
    None
}

/// The WindowServer's answer to "which window receives a mouse-down here".
fn hit_test_at(marker: MainThreadMarker, rect: Rect, primary_height: f64) -> isize {
    let point = center(rect);
    NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(
        NSPoint::new(point.x, primary_height - point.y),
        0,
        marker,
    )
}

/// Wait for WindowServer to commit the overlay frame and input shape that the
/// preceding presentation pass installed, then assert the hit test at `rect`.
///
/// `NSWindow.windowNumber(at:)` is answered by the WindowServer, so reading it
/// in the same run loop turn as `orderFrontRegardless` or a shape install can
/// observe the previous frame. Pumping the main loop between bounded attempts
/// is the minimum wait that makes the read truthful: a fixed sleep would be
/// both slower and no more correct, and skipping the assertion would hide a
/// real shape regression.
fn wait_for_overlay_hit(
    marker: MainThreadMarker,
    interaction: &spool_platform::SystemInteraction,
    window_number: isize,
    rect: Rect,
    primary_height: f64,
    expected: ExpectedHit,
    label: &str,
) -> Result<(), ProbeFailure> {
    let mut last_hit = 0;
    let mut last_onscreen = None;
    let settled = retry_settled(
        OVERLAY_HIT_ATTEMPTS,
        || {
            last_onscreen = interaction
                .overlay_attributes()
                .iter()
                .find(|attributes| attributes.window_number == window_number)
                .and_then(|attributes| attributes.windowserver_is_onscreen);
            last_hit = hit_test_at(marker, rect, primary_height);
            overlay_read_settled(window_number, expected, last_onscreen, last_hit).then_some(())
        },
        || pump_main_loop(OVERLAY_HIT_INTERVAL),
    );
    if settled.is_some() {
        return Ok(());
    }
    let expectation = match expected {
        ExpectedHit::Overlay => format!("overlay #{window_number}"),
        ExpectedHit::AnythingElse => format!("any window other than overlay #{window_number}"),
    };
    Err(ProbeFailure::Failed(format!(
        "overlay probe: {label} at {:?} expected {expectation}, got window #{last_hit} \
         after {OVERLAY_HIT_ATTEMPTS} pumped attempts
         (overlay #{window_number} windowserver_is_onscreen={last_onscreen:?})",
        center(rect)
    )))
}

/// The per-Space Floating overlay contract: one resident full-screen panel,
/// a static input shape equal to the Slot Drag Handle plus every Split Handle
/// rectangle, layers that survive pause without a window rebuild, and a hit
/// test that follows the shape.
fn verify_interaction_overlay_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("overlay contract needs the main thread".into()))?;
    let presentation = spool_domain::InteractionPresentationSpec::default();
    let mut interaction = spool_platform::SystemInteraction::new(presentation)
        .map_err(|error| ProbeFailure::Failed(format!("create overlay probe: {error}")))?;
    let displays = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read overlay probe displays: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("overlay probe found no display showing a Space".into())
        })?;
    // The overlay is only created from a Visible Space path; a Space no
    // display currently shows has no owner display.
    let space = display
        .current_space
        .ok_or_else(|| ProbeFailure::Failed("overlay probe display had no current Space".into()))?;
    let slot_handle = Rect::new(
        display.frame.origin.x + 100.0,
        display.frame.origin.y + 100.0,
        presentation.slot_drag_handle.width,
        presentation.slot_drag_handle.height,
    );
    let split_handle = Rect::new(
        display.frame.origin.x + 300.0,
        display.frame.origin.y + 200.0,
        8.0,
        64.0,
    );
    let slot_placement = SlotDragHandlePlacement {
        space_id: space,
        source_slot: 0,
        source_window: WindowId(1),
        slot_rect: display.visible_frame,
        handle_rect: slot_handle,
    };
    let split_placement = SplitHandlePlacement {
        split_id: spool_domain::NodeId(1),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: split_handle,
        parent_rect: display.visible_frame,
        available_length: display.visible_frame.size.width,
    };
    let local = |rect: Rect| {
        Rect::new(
            rect.origin.x - display.frame.origin.x,
            rect.origin.y - display.frame.origin.y,
            rect.size.width,
            rect.size.height,
        )
    };
    let show_handles = |interaction: &mut spool_platform::SystemInteraction| {
        interaction.update_slot_drag_handle_for_space(space, Some(slot_placement.clone()));
        interaction.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));
    };

    show_handles(&mut interaction);
    let attributes = interaction.overlay_attributes();
    let [overlay] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "overlay probe expected one resident overlay, got {}",
            attributes.len()
        )));
    };
    if !overlay.is_visible
        || overlay.ignores_mouse_events
        || !overlay.nonactivating_panel
        || !overlay.accepts_first_mouse
        || !overlay.transient
        || overlay.can_join_all_spaces
        || !overlay.ignores_cycle
    {
        return Err(ProbeFailure::Failed(format!(
            "interaction overlay window contract mismatch: {overlay:?}"
        )));
    }
    if overlay.input_shape_rects != [local(slot_handle), local(split_handle)]
        || overlay.interactive_layer_count != 2
        || overlay.decoration_layer_count != 0
        || overlay.estimated_surface_bytes == 0
    {
        return Err(ProbeFailure::Failed(format!(
            "interaction overlay shape/layers mismatch: shape={:?} interactive={} decoration={} estimated={}",
            overlay.input_shape_rects,
            overlay.interactive_layer_count,
            overlay.decoration_layer_count,
            overlay.estimated_surface_bytes
        )));
    }
    if (overlay.frame.origin.x - display.frame.origin.x).abs() > 0.5
        || (overlay.frame.origin.y - display.frame.origin.y).abs() > 0.5
        || (overlay.frame.size.width - display.frame.size.width).abs() > 0.5
        || (overlay.frame.size.height - display.frame.size.height).abs() > 0.5
    {
        return Err(ProbeFailure::Failed(format!(
            "interaction overlay frame {:?} is not the owner display frame {:?}",
            overlay.frame, display.frame
        )));
    }
    let window_number = overlay.window_number;
    let estimated_bytes = overlay.estimated_surface_bytes;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;

    // A Known Space set that still contains the Space must keep the window.
    interaction.retain_split_handle_spaces(&BTreeSet::from([space]));
    if interaction.overlay_attributes().len() != 1 {
        return Err(ProbeFailure::Failed(
            "retaining the Known Space set destroyed a resident overlay".into(),
        ));
    }

    // Pause keeps the window but drops every layer and the shape; resume
    // repopulates the same window without a rebuild.
    interaction.clear_interaction_presentation();
    let attributes = interaction.overlay_attributes();
    let [paused] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "pausing destroyed the resident overlay".into(),
        ));
    };
    if !paused.is_visible
        || !paused.input_shape_rects.is_empty()
        || paused.interactive_layer_count != 0
        || paused.decoration_layer_count != 0
        || paused.window_number != window_number
    {
        return Err(ProbeFailure::Failed(format!(
            "paused overlay must stay resident and click-through: {paused:?}"
        )));
    }
    show_handles(&mut interaction);
    let attributes = interaction.overlay_attributes();
    let [resumed] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "resuming lost the resident overlay".into(),
        ));
    };
    if resumed.window_number != window_number
        || resumed.input_shape_rects != [local(slot_handle), local(split_handle)]
        || resumed.interactive_layer_count != 2
    {
        return Err(ProbeFailure::Failed(format!(
            "resume rebuilt or mis-shaped the overlay: {resumed:?}"
        )));
    }

    // Pure-drawing surfaces become layers but never grow the input shape, and
    // a click on them still passes through.
    let decoration = Rect::new(
        display.frame.origin.x + 400.0,
        display.frame.origin.y + 150.0,
        200.0,
        150.0,
    );
    let maximized = Rect::new(
        display.visible_frame.origin.x,
        display.visible_frame.origin.y,
        display.visible_frame.size.width,
        display.visible_frame.size.height,
    );
    interaction.present_overlay_surfaces(
        Some(space),
        &[
            BackdropSurface {
                key: BackdropSurfaceKey::Window(WindowId(2)),
                state: spool_domain::BackdropState::DragTarget,
                rect: decoration,
                corner_radius: 16.0,
            },
            BackdropSurface {
                key: BackdropSurfaceKey::Window(WindowId(1)),
                state: spool_domain::BackdropState::Maximized,
                rect: maximized,
                corner_radius: 10.0,
            },
        ],
    );
    let attributes = interaction.overlay_attributes();
    let [overlay] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "presenting decorations destroyed the resident overlay".into(),
        ));
    };
    if overlay.decoration_layer_count != 2
        || overlay.interactive_layer_count != 2
        || overlay.input_shape_rects != [local(slot_handle), local(split_handle)]
    {
        return Err(ProbeFailure::Failed(format!(
            "pure drawing layers changed the input shape or counts: {overlay:?}"
        )));
    }

    let outside = Rect::new(
        display.frame.origin.x + 700.0,
        display.frame.origin.y + 700.0,
        1.0,
        1.0,
    );
    // Every check below is answered by WindowServer. `show_handles` ordered the
    // panel in and installed the shape in this same run loop turn, so the
    // surface may not be committed yet; each assertion waits for its own
    // commit instead of reading a stale frame. The in-shape handles are
    // asserted first so the shared commit is proven before the pass-through
    // points are read.
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        slot_handle,
        primary_height,
        ExpectedHit::Overlay,
        "the Slot Drag Handle center",
    )?;
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::Overlay,
        "the Split Handle center",
    )?;
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        outside,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point outside every handle",
    )?;
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        decoration,
        primary_height,
        ExpectedHit::AnythingElse,
        "a pure drawing layer",
    )?;
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        maximized,
        primary_height,
        ExpectedHit::AnythingElse,
        "the maximized surface",
    )?;
    interaction.present_overlay_surfaces(Some(space), &[]);
    let attributes = interaction.overlay_attributes();
    let [overlay] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "clearing decorations destroyed the resident overlay".into(),
        ));
    };
    if overlay.decoration_layer_count != 0 {
        return Err(ProbeFailure::Failed(format!(
            "cancelled decorations left layers behind: {overlay:?}"
        )));
    }

    // Removing the boundary must shrink the shape in the same pass.
    interaction.update_split_handles_for_space(space, &[]);
    let attributes = interaction.overlay_attributes();
    let [overlay] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "removing every Split Handle destroyed the resident overlay".into(),
        ));
    };
    if overlay.input_shape_rects != [local(slot_handle)] || overlay.interactive_layer_count != 1 {
        return Err(ProbeFailure::Failed(format!(
            "removing the Split Handle left a stale shape: {overlay:?}"
        )));
    }
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the removed Split Handle center",
    )?;

    interaction.update_slot_drag_handle_for_space(space, None);
    let attributes = interaction.overlay_attributes();
    let [overlay] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "clearing the Slot Drag Handle destroyed the resident overlay".into(),
        ));
    };
    if !overlay.is_visible
        || !overlay.input_shape_rects.is_empty()
        || overlay.interactive_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "cleared overlay must stay resident with an empty shape: {overlay:?}"
        )));
    }
    wait_for_overlay_hit(
        marker,
        &interaction,
        window_number,
        slot_handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the cleared Slot Drag Handle center",
    )?;
    let (overlay_count, estimated_total, resident) = interaction.overlay_memory_report();
    let resident = resident.ok_or_else(|| {
        ProbeFailure::Failed("overlay probe could not sample the process footprint".into())
    })?;
    interaction.retain_split_handle_spaces(&BTreeSet::new());
    interaction.retain_split_handle_spaces(&BTreeSet::new());
    if !interaction.overlay_attributes().is_empty() {
        return Err(ProbeFailure::Failed(
            "retiring the Known Space set kept an overlay window".into(),
        ));
    }
    probe_log!(
        "interaction_overlay_contract=pass window:{window_number} space:{} shape_hit:true split_union:true empty_shape_passthrough:true resident_pause:true overlay_estimated_bytes:{estimated_bytes} overlay_count:{overlay_count} estimated_total:{estimated_total} resident_bytes:{resident}",
        space.0
    );
    Ok(())
}

fn verify_slot_drag_backdrop_contract() -> Result<(), ProbeFailure> {
    // Drag outlines belong to the Floating overlay; the band paints a
    // configured padding-band tint only.
    let mut presentation = BackdropPresentationSpec::default();
    for state in [
        &mut presentation.drag_source,
        &mut presentation.drag_target,
        &mut presentation.drag_target_active,
    ] {
        state.background = BackdropColor::Rgba(255, 255, 255, 32);
    }
    let mut backdrop = spool_platform::SystemBackdrop::new(presentation)
        .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag probe: {error}")))?;
    // A per-Space window only orders in while its own Space is visible, and
    // that is what binds it to the Space; the probe must present for the Space
    // a display actually shows, not a synthetic ID.
    let space = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read Slot Drag probe displays: {error}")))?
        .iter()
        .find_map(|display| display.current_space)
        .ok_or_else(|| {
            ProbeFailure::Failed("Slot Drag probe found no display showing a Space".into())
        })?;
    let surfaces = [
        BackdropSurface {
            key: BackdropSurfaceKey::Window(WindowId(1)),
            state: BackdropState::DragSource,
            rect: Rect::new(20.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
        BackdropSurface {
            key: BackdropSurfaceKey::Window(WindowId(2)),
            state: BackdropState::DragTarget,
            rect: Rect::new(280.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
        BackdropSurface {
            key: BackdropSurfaceKey::Window(WindowId(3)),
            state: BackdropState::DragTargetActive,
            rect: Rect::new(540.0, 20.0, 240.0, 180.0),
            corner_radius: 16.0,
        },
    ];
    backdrop.present(Some(space), &surfaces);
    let attributes = backdrop.drag_surface_attributes();
    if attributes.len() != surfaces.len() {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag backdrop probe expected {} windows, got {}",
            surfaces.len(),
            attributes.len()
        )));
    }
    if attributes.iter().any(|window| {
        !window.is_visible
            || window.is_key_window
            || window.is_main_window
            || !window.ignores_mouse_events
            || window.accepts_first_mouse
            || !window.transient
            || window.can_join_all_spaces
            || !window.ignores_cycle
    }) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag backdrop window contract mismatch: {attributes:?}"
        )));
    }
    let window_numbers = attributes
        .iter()
        .map(|window| window.window_number)
        .collect::<Vec<_>>();
    // Hover moves the active state between two existing targets. Stable keys
    // must reuse the same AppKit windows instead of creating new ones.
    let mut hovered = surfaces;
    hovered[1].state = BackdropState::DragTargetActive;
    hovered[2].state = BackdropState::DragTarget;
    backdrop.present(Some(space), &hovered);
    let hovered_numbers = backdrop
        .drag_surface_attributes()
        .iter()
        .map(|window| window.window_number)
        .collect::<Vec<_>>();
    if hovered_numbers != window_numbers {
        return Err(ProbeFailure::Failed(format!(
            "hovering a different target recreated windows: {window_numbers:?} -> {hovered_numbers:?}"
        )));
    }
    backdrop.present(Some(space), &[]);
    if !backdrop.drag_surface_attributes().is_empty() {
        return Err(ProbeFailure::Failed(
            "Slot Drag backdrop windows remained visible after cancellation".into(),
        ));
    }
    // A border-only drag state belongs to the Floating overlay; the band must
    // not open a second outline window for it.
    let mut outline_only = spool_platform::SystemBackdrop::new(BackdropPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create band outline probe: {error}")))?;
    outline_only.present(
        Some(space),
        &[BackdropSurface {
            key: BackdropSurfaceKey::Window(WindowId(4)),
            state: spool_domain::BackdropState::DragSource,
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            corner_radius: 16.0,
        }],
    );
    if !outline_only.drag_surface_attributes().is_empty() {
        return Err(ProbeFailure::Failed(
            "the BelowNormal band painted a drag outline".into(),
        ));
    }
    probe_log!(
        "slot_drag_backdrop_contract=pass windows:{} reused_on_hover:true key:false main:false mouse_ignored:true first_mouse:false transient:true ignores_cycle:true",
        attributes.len()
    );
    Ok(())
}

fn probe_real_daemon_interactions(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    _pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
    profile_lifecycle: bool,
) -> Result<(), ProbeFailure> {
    verify_interaction_overlay_contract()?;
    verify_slot_drag_backdrop_contract()?;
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

    // Handles are overlay layers now, so their rectangles come from the same
    // tree geometry the daemon lays out, not from a window inventory.
    let read_placements = || -> Result<Vec<SplitHandlePlacement>, ProbeFailure> {
        let tree = send_probe_rpc(
            &socket,
            r#"{"id":"handle-placement","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        split_handle_placements_from_tree(desktop, &tree)
    };

    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;

    let mut verified = Vec::new();
    for vertical_split in [false, true] {
        let frame_deadline = Instant::now() + Duration::from_secs(5);
        let mut selected = None;
        while Instant::now() < frame_deadline {
            pump_main_loop(Duration::from_millis(100));
            selected = read_placements()?.into_iter().find(|placement| {
                matches!(placement.orientation, SplitOrientation::Vertical) == vertical_split
            });
            if selected.is_some() {
                break;
            }
        }
        let Some(placement) = selected else {
            continue;
        };
        let start = center(placement.handle_rect);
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
            "real_daemon_handle_selection split:{}:{} orientation:{} frame:{:?} start:{start:?}",
            placement.split_id.0,
            placement.left_child_index,
            if vertical_split {
                "vertical"
            } else {
                "horizontal"
            },
            placement.handle_rect
        );

        post_mouse_sequence(start, end, end, CGEventFlags::empty())?;

        // Re-derive the same boundary from the post-drag tree; the handle
        // moved with the ratio, and the second drag starts from its new rect.
        let moved_deadline = Instant::now() + Duration::from_secs(1);
        let mut moved_placement = None;
        while Instant::now() < moved_deadline {
            pump_main_loop(Duration::from_millis(25));
            let tree = send_probe_rpc(
                &socket,
                r#"{"id":"handle-tree-moved","method":"tree"}"#,
                Duration::from_secs(5),
            )?;
            moved_placement = split_handle_placements_from_tree(desktop, &tree)?
                .into_iter()
                .find(|candidate| {
                    candidate.split_id == placement.split_id
                        && candidate.left_child_index == placement.left_child_index
                });
            if moved_placement.is_some() {
                break;
            }
        }
        let second_start = moved_placement
            .map(|placement| center(placement.handle_rect))
            .ok_or_else(|| {
                ProbeFailure::Failed(format!(
                    "handle did not survive its first drag: orientation={} start={start:?} end={end:?}",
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
            "real_daemon_split_handle_drag=pass split:{}:{} orientation:{} consecutive:2 changed_ratio:{:?} latency:{second_latency:?} ratios:{before_ratios:?}->{after_ratios:?}",
            placement.split_id.0,
            placement.left_child_index,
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

    if profile_lifecycle {
        let display = desktop
            .displays()
            .map_err(|error| ProbeFailure::Failed(format!("profile displays: {error}")))?
            .into_iter()
            .find(|display| display.is_active)
            .or_else(|| desktop.displays().ok()?.into_iter().next())
            .ok_or_else(|| ProbeFailure::Failed("profile probe had no display".into()))?;
        let horizontal_handle = read_placements()?
            .into_iter()
            .find(|placement| matches!(placement.orientation, SplitOrientation::Horizontal))
            .ok_or_else(|| ProbeFailure::Failed("profile probe had no horizontal handle".into()))?;
        let minimum_start = center(horizontal_handle.handle_rect);
        let minimum_end = Point::new(display.visible_frame.origin.x, minimum_start.y);
        post_mouse_sequence(
            minimum_start,
            minimum_end,
            minimum_end,
            CGEventFlags::empty(),
        )?;
        pump_main_loop(Duration::from_millis(250));
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;

        let dragged_tree = send_probe_rpc(
            &socket,
            r#"{"id":"profile-tree-before","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let profile_space = current_space_id(&dragged_tree)?;
        let dragged_profile = persisted_profile_ratios(&probe_root, profile_space)?;
        let dragged_tree_ratios = tree_ratios(&dragged_tree);
        let constrained_window = tree_window_ids(&dragged_tree)
            .first()
            .copied()
            .ok_or_else(|| ProbeFailure::Failed("profile tree had no windows".into()))?;
        let minimum_width = desktop
            .size_limits(constrained_window)
            .map_err(|error| ProbeFailure::Failed(format!("profile size limits: {error}")))?
            .min_width
            .filter(|width| *width > 0.0)
            .ok_or_else(|| {
                ProbeFailure::Failed(format!(
                    "profile helper minimum width was unavailable for {constrained_window:?}"
                ))
            })?;
        let minimum_deadline = Instant::now() + Duration::from_secs(2);
        let mut minimum_frame = None;
        while Instant::now() < minimum_deadline {
            pump_main_loop(Duration::from_millis(50));
            minimum_frame = desktop
                .live_window(constrained_window)
                .map_err(|error| ProbeFailure::Failed(format!("minimum frame read: {error}")))?
                .and_then(|window| window.frame);
            if minimum_frame.is_some_and(|frame| frame.size.width + 1.0 >= minimum_width) {
                break;
            }
        }
        if dragged_profile[0] > 0.002
            || !minimum_frame.is_some_and(|frame| frame.size.width + 1.0 >= minimum_width)
        {
            return Err(ProbeFailure::Failed(format!(
                "handle edit did not reach the minimum-frame boundary: profile={dragged_profile:?} min={minimum_width} frame={minimum_frame:?}"
            )));
        }
        let minimum_profile = dragged_profile.clone();
        let store_before_invalid = fs::read(probe_root.join("profiles.json")).map_err(|error| {
            ProbeFailure::Failed(format!("read profile before invalid ratio: {error}"))
        })?;
        let invalid_ratio = send_probe_rpc(
            &socket,
            r#"{"id":"profile-invalid","method":"layout","params":{"operation":"profileSet","slot":"0","ratio":"1"}}"#,
            Duration::from_secs(5),
        )?;
        if rpc_response_succeeded(&invalid_ratio) {
            return Err(ProbeFailure::Failed(format!(
                "invalid profile ratio was accepted: {invalid_ratio}"
            )));
        }
        let store_after_invalid = fs::read(probe_root.join("profiles.json")).map_err(|error| {
            ProbeFailure::Failed(format!("read profile after invalid ratio: {error}"))
        })?;
        let tree_after_invalid = send_probe_rpc(
            &socket,
            r#"{"id":"profile-tree-after-invalid","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if store_after_invalid != store_before_invalid
            || ratios_changed(&dragged_tree_ratios, &tree_ratios(&tree_after_invalid))
        {
            return Err(ProbeFailure::Failed(
                "invalid profile ratio changed memory or persistent state".into(),
            ));
        }

        let reset = send_probe_rpc(
            &socket,
            r#"{"id":"profile-reset","method":"layout","params":{"operation":"reset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_applied(&reset) {
            return Err(ProbeFailure::Failed(format!(
                "profile reset failed: {reset}"
            )));
        }
        let reset_profile = persisted_profile_ratios(&probe_root, profile_space)?;
        if reset_profile.len() != minimum_profile.len()
            || reset_profile
                .iter()
                .any(|ratio| (*ratio - spool_domain::DEFAULT_SLOT_RATIO).abs() > 1e-12)
        {
            return Err(ProbeFailure::Failed(format!(
                "profile reset did not fill the current profile with defaults: {reset_profile:?}"
            )));
        }

        let undo_reset = send_probe_rpc(
            &socket,
            r#"{"id":"profile-undo-reset","method":"layout","params":{"operation":"undoReset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_applied(&undo_reset)
            || persisted_profile_ratios(&probe_root, profile_space)? != minimum_profile
        {
            return Err(ProbeFailure::Failed(format!(
                "undoReset did not restore the complete handle-edited profile: {undo_reset}"
            )));
        }

        let reset_before_set = send_probe_rpc(
            &socket,
            r#"{"id":"profile-reset-before-set","method":"layout","params":{"operation":"reset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_applied(&reset_before_set) {
            return Err(ProbeFailure::Failed(format!(
                "reset before profile set failed: {reset_before_set}"
            )));
        }

        let profile_set = send_probe_rpc(
            &socket,
            r#"{"id":"profile-set","method":"layout","params":{"operation":"profileSet","slot":"0","ratio":"0.5"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_applied(&profile_set) {
            return Err(ProbeFailure::Failed(format!(
                "profile set failed: {profile_set}"
            )));
        }
        let persisted_set = persisted_profile_ratios(&probe_root, profile_space)?;
        let expected_set = minimum_profile
            .iter()
            .enumerate()
            .map(|(slot, ratio)| if slot == 0 { 0.5 } else { *ratio })
            .collect::<Vec<_>>();
        if persisted_set != expected_set {
            return Err(ProbeFailure::Failed(format!(
                "profile set changed the wrong slots: expected={expected_set:?} actual={persisted_set:?}"
            )));
        }
        let undo_after_set = send_probe_rpc(
            &socket,
            r#"{"id":"profile-undo-after-set","method":"layout","params":{"operation":"undoReset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_outcome(&undo_after_set, "noResetSnapshot") {
            return Err(ProbeFailure::Failed(format!(
                "successful profile set did not invalidate reset snapshot: {undo_after_set}"
            )));
        }

        let reset_again = send_probe_rpc(
            &socket,
            r#"{"id":"profile-reset-again","method":"layout","params":{"operation":"reset"}}"#,
            Duration::from_secs(5),
        )?;
        let undo_again = send_probe_rpc(
            &socket,
            r#"{"id":"profile-undo-again","method":"layout","params":{"operation":"undoReset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_applied(&reset_again)
            || !profile_applied(&undo_again)
            || persisted_profile_ratios(&probe_root, profile_space)? != expected_set
        {
            return Err(ProbeFailure::Failed(format!(
                "repeated reset/undo did not restore the pre-reset profile: reset={reset_again} undo={undo_again}"
            )));
        }
        let persisted_tree = send_probe_rpc(
            &socket,
            r#"{"id":"profile-tree-persisted","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        let persisted_tree_ratios = tree_ratios(&persisted_tree);
        probe_log!(
            "real_daemon_profile_lifecycle=pass invalid:unchanged reset:defaults undo:restored set:invalidatedReset"
        );

        stop_probe_daemon(&socket, &mut child);
        child = spawn_probe_daemon_with_windows(&daemon, window_ids, &probe_root, &socket)?;
        wait_for_live_socket(&socket, Duration::from_secs(5))?;
        wait_for_log_stage(
            &probe_root.join("daemon.log"),
            "run_loop_enter",
            Duration::from_secs(5),
        )?;
        pump_main_loop(Duration::from_millis(500));
        wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
        let restarted_tree = send_probe_rpc(
            &socket,
            r#"{"id":"profile-tree-restarted","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        if persisted_profile_ratios(&probe_root, profile_space)? != expected_set
            || ratios_changed(&persisted_tree_ratios, &tree_ratios(&restarted_tree))
        {
            return Err(ProbeFailure::Failed(format!(
                "profile did not survive daemon restart: expected={expected_set:?} tree={restarted_tree}"
            )));
        }
        let undo_after_restart = send_probe_rpc(
            &socket,
            r#"{"id":"profile-undo-after-restart","method":"layout","params":{"operation":"undoReset"}}"#,
            Duration::from_secs(5),
        )?;
        if !profile_outcome(&undo_after_restart, "noResetSnapshot") {
            return Err(ProbeFailure::Failed(format!(
                "daemon restart preserved an in-memory undo snapshot: {undo_after_restart}"
            )));
        }
        probe_log!("real_daemon_profile_restart=pass ratios:{expected_set:?} undo:noResetSnapshot");
    }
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

pub(super) fn tree_window_ids(response: &str) -> Vec<WindowId> {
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

pub(super) fn tree_ratios(response: &str) -> Vec<f64> {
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

fn current_space_id(response: &str) -> Result<SpaceId, ProbeFailure> {
    let value: serde_json::Value = serde_json::from_str(response)
        .map_err(|error| ProbeFailure::Failed(format!("decode tree response: {error}")))?;
    value
        .get("data")
        .and_then(|data| data.get("spaces"))
        .and_then(serde_json::Value::as_array)
        .and_then(|spaces| {
            spaces.iter().find(|space| {
                space.get("current").and_then(serde_json::Value::as_bool) == Some(true)
            })
        })
        .and_then(|space| space.get("spaceId"))
        .and_then(serde_json::Value::as_str)
        .and_then(|space| space.parse::<u64>().ok())
        .map(SpaceId)
        .ok_or_else(|| ProbeFailure::Failed("tree response had no current SpaceId".into()))
}

fn persisted_profile_ratios(root: &Path, space: SpaceId) -> Result<Vec<f64>, ProbeFailure> {
    let path = root.join("profiles.json");
    let bytes = fs::read(&path)
        .map_err(|error| ProbeFailure::Failed(format!("read profile store: {error}")))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| ProbeFailure::Failed(format!("decode profile store: {error}")))?;
    let profiles = value
        .get("spaces")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| ProbeFailure::Failed("profile store had no spaces object".into()))?;
    let ratios = profiles
        .get(&space.0.to_string())
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!("profile store had no profile for Space {space:?}"))
        })?;
    ratios
        .iter()
        .map(|ratio| {
            ratio
                .as_f64()
                .ok_or_else(|| ProbeFailure::Failed("profile ratio was not numeric".into()))
        })
        .collect()
}

fn rpc_response_succeeded(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("success").and_then(serde_json::Value::as_bool))
        == Some(true)
}

fn profile_applied(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .is_some_and(|value| {
            value.get("success").and_then(serde_json::Value::as_bool) == Some(true)
                && value
                    .get("data")
                    .and_then(|data| data.get("status"))
                    .and_then(serde_json::Value::as_str)
                    == Some("applied")
        })
}

fn profile_outcome(response: &str, expected: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .is_some_and(|value| {
            value.get("success").and_then(serde_json::Value::as_bool) == Some(true)
                && value
                    .get("data")
                    .and_then(|data| data.get("outcome"))
                    .and_then(serde_json::Value::as_str)
                    == Some(expected)
        })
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

/// A point on the native titlebar that stays clear of the traffic lights and
/// of the Spool-owned Slot Drag Handle, which is centered at the top of the
/// focused tiled Slot.
pub(super) fn titlebar_point(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width * 0.3,
        rect.origin.y + rect.size.height.min(20.0) / 2.0,
    )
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

#[cfg(test)]
mod tests {
    use super::{
        ExpectedHit, FrameReadOutcome, LIVE_FRAME_ATTEMPTS, OverlayHitVerdict, classify_frame_read,
        classify_overlay_hit, hit_is_settled, overlay_read_settled, read_live_frame, retry_settled,
        slot_drag_fixture, unsettled_overlay_hit,
    };
    use spool_domain::{ProcessId, ReadError, Rect, Window, WindowId, WindowLayer};

    #[test]
    fn overlay_hit_expectation_is_direction_sensitive() {
        assert!(hit_is_settled(42, ExpectedHit::Overlay, 42));
        assert!(!hit_is_settled(42, ExpectedHit::Overlay, 7));

        assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 7));
        assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 0));
        assert!(!hit_is_settled(42, ExpectedHit::AnythingElse, 42));
    }

    #[test]
    fn an_overlay_reported_off_screen_never_counts_as_settled() {
        assert!(!overlay_read_settled(
            42,
            ExpectedHit::Overlay,
            Some(false),
            42
        ));
        assert!(!overlay_read_settled(
            42,
            ExpectedHit::AnythingElse,
            Some(false),
            7
        ));
    }

    #[test]
    fn an_absent_or_onscreen_overlay_lets_the_hit_test_decide() {
        // `None` means the window is missing from the CoreGraphics list or the
        // list is unreadable; only an explicit `false` blocks the read.
        for onscreen in [None, Some(true)] {
            assert!(overlay_read_settled(42, ExpectedHit::Overlay, onscreen, 42));
            assert!(!overlay_read_settled(42, ExpectedHit::Overlay, onscreen, 7));
        }
    }

    #[test]
    fn retry_returns_the_first_settled_observation_without_waiting() {
        let mut waits = 0;
        let settled = retry_settled(5, || Some("committed"), || waits += 1);
        assert_eq!(settled, Some("committed"));
        assert_eq!(waits, 0, "a settled first read must not pump the loop");
    }

    #[test]
    fn retry_pumps_between_attempts_until_the_read_settles() {
        let mut polls = 0;
        let mut waits = 0;
        let settled = retry_settled(
            5,
            || {
                polls += 1;
                (polls == 3).then_some(polls)
            },
            || waits += 1,
        );
        assert_eq!(settled, Some(3));
        assert_eq!(polls, 3);
        assert_eq!(waits, 2, "one pump between each pair of attempts");
    }

    #[test]
    fn retry_exhausts_its_budget_without_an_extra_wait() {
        let mut polls = 0;
        let mut waits = 0;
        let settled: Option<()> = retry_settled(
            4,
            || {
                polls += 1;
                None
            },
            || waits += 1,
        );
        assert_eq!(settled, None);
        assert_eq!(polls, 4);
        assert_eq!(waits, 3, "no pump after the final attempt");
    }

    #[test]
    fn the_slot_drag_fixture_manages_only_the_first_three_helper_windows() {
        let window_ids = [WindowId(11), WindowId(12), WindowId(13), WindowId(14)];
        let fixture = slot_drag_fixture(&window_ids).unwrap();
        assert_eq!(fixture.tiled, &window_ids[..3]);
        assert_eq!(
            fixture.excluded,
            &[WindowId(14)],
            "the helper's Fixed Floating Window must be named, not silently dropped"
        );
    }

    #[test]
    fn a_helper_with_only_three_windows_excludes_nothing() {
        let window_ids = [WindowId(11), WindowId(12), WindowId(13)];
        let fixture = slot_drag_fixture(&window_ids).unwrap();
        assert_eq!(fixture.tiled, &window_ids[..]);
        assert!(fixture.excluded.is_empty());
    }

    #[test]
    fn a_slot_drag_fixture_rejects_a_helper_with_fewer_than_three_windows() {
        let error = slot_drag_fixture(&[WindowId(11), WindowId(12)]).unwrap_err();
        let message = format!("{error:?}");
        assert!(
            message.contains("needs three tiled helper windows"),
            "{message}"
        );
    }

    #[test]
    fn a_warming_or_invalidated_ax_generation_is_transient() {
        for reason in [
            "AX window snapshot is warming",
            "AX window snapshot was invalidated",
        ] {
            assert_eq!(
                classify_frame_read(Err(ReadError::Unavailable(reason.into()))),
                FrameReadOutcome::Transient(reason.into())
            );
        }
    }

    #[test]
    fn a_denied_accessibility_read_is_permanent() {
        assert_eq!(
            classify_frame_read(Err(ReadError::AccessibilityDenied)),
            FrameReadOutcome::Permanent("Accessibility permission is not granted".into())
        );
    }

    #[test]
    fn a_present_frame_is_settled_on_the_first_read() {
        let frame = Rect::new(100.0, 50.0, 640.0, 480.0);
        assert_eq!(
            classify_frame_read(Ok(Some(frame))),
            FrameReadOutcome::Frame(frame)
        );
    }

    #[test]
    fn a_live_frame_is_retried_across_warming_generations() {
        let frame = Rect::new(10.0, 20.0, 640.0, 480.0);
        let reads = std::cell::Cell::new(0);
        let waits = std::cell::Cell::new(0);
        let settled = read_live_frame(
            WindowId(7),
            "source",
            || {
                let attempt = reads.get();
                reads.set(attempt + 1);
                if attempt < 2 {
                    Err(ReadError::Unavailable(
                        "AX window snapshot is warming".into(),
                    ))
                } else {
                    Ok(Some(frame))
                }
            },
            || waits.set(waits.get() + 1),
        )
        .unwrap();
        assert_eq!(settled, frame);
        assert_eq!(reads.get(), 3);
        assert_eq!(waits.get(), 2, "one pump between each pair of attempts");
    }

    #[test]
    fn a_window_without_a_published_frame_is_retried() {
        let frame = Rect::new(1.0, 2.0, 3.0, 4.0);
        let mut reads = 0;
        let settled = read_live_frame(
            WindowId(7),
            "target",
            || {
                reads += 1;
                if reads == 1 {
                    Ok(None)
                } else {
                    Ok(Some(frame))
                }
            },
            || {},
        )
        .unwrap();
        assert_eq!(settled, frame);
        assert_eq!(reads, 2);
    }

    #[test]
    fn a_permanent_live_frame_read_fails_without_waiting() {
        let mut reads = 0;
        let mut waits = 0;
        let error = read_live_frame(
            WindowId(7),
            "source",
            || {
                reads += 1;
                Err(ReadError::AccessibilityDenied)
            },
            || waits += 1,
        )
        .unwrap_err();
        assert_eq!(reads, 1, "a permanent read must not spend the retry budget");
        assert_eq!(waits, 0);
        let message = format!("{error:?}");
        assert!(
            message.contains("Accessibility permission is not granted"),
            "{message}"
        );
    }

    #[test]
    fn an_exhausted_live_frame_budget_names_the_last_read() {
        let mut reads = 0;
        let mut waits = 0;
        let error = read_live_frame(
            WindowId(7),
            "source",
            || {
                reads += 1;
                Err(ReadError::Unavailable(
                    "AX window snapshot was invalidated".into(),
                ))
            },
            || waits += 1,
        )
        .unwrap_err();
        assert_eq!(reads, LIVE_FRAME_ATTEMPTS);
        assert_eq!(waits, LIVE_FRAME_ATTEMPTS - 1);
        let message = format!("{error:?}");
        assert!(
            message.contains("AX window snapshot was invalidated"),
            "{message}"
        );
        assert!(
            message.contains(&format!("after {LIVE_FRAME_ATTEMPTS} pumped attempts")),
            "{message}"
        );
    }

    const DAEMON: ProcessId = ProcessId(4242);

    fn window(id: u32, pid: i32, layer: WindowLayer) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: None,
            layer,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        }
    }

    #[test]
    fn a_daemon_non_normal_window_winning_the_hit_test_is_an_overlay() {
        let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
        assert_eq!(
            classify_overlay_hit(4, &windows, DAEMON),
            OverlayHitVerdict::DaemonOverlay {
                window: windows[0].clone()
            }
        );
    }

    #[test]
    fn a_helper_window_winning_the_hit_test_clears_the_assertion() {
        // The resident overlay is in the inventory, but it is not the window
        // the WindowServer says receives the mouse-down.
        let windows = [
            window(4, DAEMON.0, WindowLayer::Floating),
            window(7, 999, WindowLayer::Normal),
        ];
        assert_eq!(
            classify_overlay_hit(7, &windows, DAEMON),
            OverlayHitVerdict::Clear { hit: WindowId(7) }
        );
    }

    #[test]
    fn a_daemon_normal_window_is_application_content_not_an_overlay() {
        let windows = [window(4, DAEMON.0, WindowLayer::Normal)];
        assert_eq!(
            classify_overlay_hit(4, &windows, DAEMON),
            OverlayHitVerdict::Clear { hit: WindowId(4) }
        );
    }

    #[test]
    fn another_processes_floating_window_is_not_spools_overlay() {
        let windows = [window(9, 999, WindowLayer::Floating)];
        assert_eq!(
            classify_overlay_hit(9, &windows, DAEMON),
            OverlayHitVerdict::Clear { hit: WindowId(9) }
        );
    }

    #[test]
    fn a_hit_test_window_missing_from_the_inventory_is_not_silently_clear() {
        let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
        assert_eq!(
            classify_overlay_hit(99, &windows, DAEMON),
            OverlayHitVerdict::Unidentified { hit: 99 }
        );
    }

    #[test]
    fn a_hit_test_with_no_window_is_not_silently_clear() {
        let windows = [window(4, DAEMON.0, WindowLayer::Floating)];
        assert_eq!(
            classify_overlay_hit(0, &windows, DAEMON),
            OverlayHitVerdict::NoHitTarget
        );
    }

    #[test]
    fn an_unreadable_inventory_reports_a_read_failure_not_an_overlay() {
        let message = unsettled_overlay_hit(&Err("CoreGraphics window list is unavailable".into()));
        assert!(message.contains("inventory was unreadable"), "{message}");
        assert!(
            message.contains("CoreGraphics window list is unavailable"),
            "{message}"
        );
        assert!(!message.contains("daemon window"), "{message}");
    }

    #[test]
    fn an_unidentified_hit_names_the_window_number() {
        let message = unsettled_overlay_hit(&Ok(OverlayHitVerdict::Unidentified { hit: 99 }));
        assert!(message.contains("#99"), "{message}");
    }

    #[test]
    fn a_missing_hit_target_is_reported_as_no_evidence() {
        let message = unsettled_overlay_hit(&Ok(OverlayHitVerdict::NoHitTarget));
        assert!(message.contains("named no window"), "{message}");
    }
}
