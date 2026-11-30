use super::focus_floating_probes::live_frame;
use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use objc2_app_kit::NSScreen;
use spool_domain::{
    BackdropColor, BackdropSurface, BackdropSurfaceKey, ContainerId, ContainerNode, ContainerTree,
    DEFAULT_SLOT_RATIO, InteractionPresentationSpec, LayoutConfig, ProcessId, ProxyInventory,
    SlotDragHandlePlacement, SlotDragState, SpaceId, SplitHandlePlacement, SplitOrientation,
    WindowId, WindowLayer, WindowTileState, evaluate_window_state_with_frame,
};
use spool_platform::{
    ExpectedMembers, LayerFacts, SpaceLayerFacts, SystemInteraction, layer_violations,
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
    fs::write(probe_root.join("config.toml"), "keys = []\n")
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
    let profile_before = effective_profile_ratios(probe_root, space, chain_before.len())?;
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
        let handle = slot_handle_placement_from_tree(desktop, &tree, source)?;
        if handle.handle_rect.contains(start) {
            return Err(ProbeFailure::Failed(format!(
                "native {label} start {start:?} landed on the Slot Drag Handle {:?}; the probe would not prove native pass-through",
                handle.handle_rect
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
    let profile_after = effective_profile_ratios(probe_root, space, chain_before.len())?;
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
/// The resident Floating Overlay covers the whole display and is
/// mouse-transparent, so finding it in the inventory proves nothing; only
/// winning the hit test does. A hit the inventory cannot identify is
/// `Unidentified`, never `Clear`: the probe must not pass because it failed to
/// read its evidence.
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
                    "a daemon window #{} (layer {:?}) won the hit test at {point:?}; no resident Spool board may receive the mouse-down outside a handle",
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
/// Margin over the 80 ms enter delay so the dwell is unambiguous even with a
/// slow event pump.
const SLOT_DWELL_MARGIN_MS: u64 = 120;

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
    verify_slot_drag_backdrop_contract()?;
    verify_idle_layer_contract()?;
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("slot-drag-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag daemon dir: {error}")))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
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

    let handle = slot_handle_placement_from_tree(desktop, &tree, source)?;
    let source_frame = live_frame(desktop, source, "source")?;
    // ADR-0038 §4: the Underlay that carries the handle sits below real
    // windows, so the press must land on the handle's uncovered strip — the
    // pixels outside the source Slot's own window. The other half stays over
    // the source window, which is what keeps the handle attached to the Slot
    // it names, but those pixels are delivered to the window, not to Spool.
    let handle_click = handle.click_point().ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "Slot Drag Handle {:?} keeps no pixel outside the focused Slot #{}(frame {:?}), so no click can reach the Underlay",
            handle.handle_rect, source.0, source_frame
        ))
    })?;
    if source_frame.contains(handle_click) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag Handle click point {handle_click:?} is still covered by the source Slot #{}(frame {:?})",
            source.0, source_frame
        )));
    }
    let attached = Point::new(
        handle_click.x - handle.handle_rect.size.width / 2.0,
        handle_click.y,
    );
    if !source_frame.contains(attached) {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag Handle {:?} is not attached to the focused Slot #{}(frame {:?})",
            handle.handle_rect, source.0, source_frame
        )));
    }
    for window_id in window_ids {
        if *window_id == source {
            continue;
        }
        let neighbour = live_frame(desktop, *window_id, "Slot Drag handle neighbour")?;
        if neighbour.contains(handle_click) {
            return Err(ProbeFailure::Failed(format!(
                "Slot Drag Handle click point {handle_click:?} is covered by tiled window #{}(frame {neighbour:?})",
                window_id.0
            )));
        }
    }
    let target_frame = live_frame(desktop, target, "target")?;

    let ratios_before = tree_ratios(&tree);
    let space = current_space_id(&tree)?;
    let profile_before = required_profile_ratios(probe_root, space, "Slot Drag profile seed")?;
    let log_path = probe_root.join("daemon.log");
    let log_offset = fs::metadata(&log_path)
        .map_err(|error| ProbeFailure::Failed(format!("stat Slot Drag daemon log: {error}")))?
        .len() as usize;

    let target_center = center(target_frame);
    // ADR-0043 §5: the handle only exists on the Floating Overlay while the
    // daemon's reveal machine shows it, and the reveal needs a real pointer
    // dwell (enter delay ≈80 ms) inside the handle's visible difference
    // before the synthetic mouse-down. Without the dwell the click falls
    // through the mouse-transparent panel and the gesture never arms.
    post_mouse_event(CGEventType::MouseMoved, handle_click, CGEventFlags::empty())?;
    thread::sleep(
        spool_domain::SLOT_DRAG_HANDLE_ENTER_DELAY + Duration::from_millis(SLOT_DWELL_MARGIN_MS),
    );
    pump_main_loop(Duration::from_millis(50));
    probe_log!(
        "slot_handle_hover_dwell point:{handle_click:?} delay_ms:{}",
        spool_domain::SLOT_DRAG_HANDLE_ENTER_DELAY.as_millis()
    );
    post_mouse_sequence(
        handle_click,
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
    let profile_after = required_profile_ratios(probe_root, space, "Slot Drag after swap")?;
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
    // The commit's presentation depends on the transition switch: with the
    // animation on, the two swapped windows begin stand-in timelines
    // (written=0, begins=2); with `layoutTransitionAnimation=false` they are
    // written instantly (written=2). Read the switch from the config the
    // daemon loaded and require exactly its shape — accepting either shape
    // would let a lost animation pass silently.
    let probe_fields = appended
        .lines()
        .filter(|line| line.contains("\"message\":\"probe interactive layout\""))
        .filter_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()?
                .get("fields")?
                .as_object()
                .cloned()
        })
        .next()
        .unwrap_or_default();
    let parse_field = |name: &str| -> usize {
        probe_fields
            .get(name)
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| raw.parse::<usize>().ok())
            .unwrap_or(0)
    };
    let written = parse_field("written");
    let begins = parse_field("begins");
    let presented = (written, begins);
    let transition_animation = layout_transition_animation_from_config(probe_root)?;
    let expected = if transition_animation { (0, 2) } else { (2, 0) };
    if presented != expected {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag commit presented {presented:?} (written, begins) but layoutTransitionAnimation={transition_animation} requires {expected:?}; appended_log={appended}"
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
        "real_daemon_slot_drag=pass source:{} target:{} focus:{} ratios_unchanged:true profile_unchanged:true interactive_layouts:{layouts} written:{written} begins:{begins} pointer_events:{pointer_events}",
        source.0,
        target.0,
        focus_after.0
    );
    Ok(())
}

/// The `layoutTransitionAnimation` value the probe's daemon config selects:
/// the one explicit `layoutTransitionAnimation = <bool>` entry, else the
/// documented default (`LayoutConfig::default()`). The Slot Drag commit's
/// expected presentation shape is derived from this, never accepted both ways.
fn layout_transition_animation_from_config(probe_root: &Path) -> Result<bool, ProbeFailure> {
    let path = probe_root.join("config.toml");
    let config = fs::read_to_string(&path).map_err(|error| {
        ProbeFailure::Failed(format!(
            "read Slot Drag daemon config {}: {error}",
            path.display()
        ))
    })?;
    let mut animation = LayoutConfig::default().layout_transition_animation;
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "layoutTransitionAnimation" {
            continue;
        }
        animation = match raw.trim() {
            "true" => true,
            "false" => false,
            other => {
                return Err(ProbeFailure::Failed(format!(
                    "Slot Drag daemon config has an unreadable layoutTransitionAnimation: {other}"
                )));
            }
        };
    }
    Ok(animation)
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

/// Constraint reads still come from the shared AX/SkyLight snapshot, so a
/// single read can land on a warming or invalidated generation. Twenty pumped
/// turns of 100 ms are the existing probe budget.
const SLOT_LIMIT_ATTEMPTS: usize = 20;
const SLOT_LIMIT_INTERVAL: Duration = Duration::from_millis(100);

/// One Slot of the fixture's Window Chain, as production layout selects it.
#[derive(Debug)]
struct SlotObservation {
    slot: usize,
    window: WindowId,
    slot_rect: Rect,
    live_frame: Rect,
    state: WindowTileState,
}

impl SlotObservation {
    fn state_label(&self) -> &'static str {
        self.state.label()
    }

    fn is_real(&self) -> bool {
        matches!(self.state, WindowTileState::Normal { .. })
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
        // The live frame is the WindowServer's answer for this window; the
        // shared AX snapshot can still be a generation behind the daemon's
        // layout and would echo the helper's own pre-tiling frame. A window
        // that exists but will not answer is UNVERIFIED here, never a
        // fabricated degraded Slot.
        let live_frame = live_frame(desktop, *window_id, "Slot Drag Slot")?;
        let state = read_slot_state(desktop, *window_id, live_frame, slot_rect, screen, &config)?;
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

/// Production layout selection for one Slot, retried because [`size_limits`]
/// still reads the shared AX snapshot and a single read can fail transiently.
/// Twenty pumped turns of 100 ms are the existing probe budget. A constraint
/// that never becomes readable is missing evidence about this Slot, so the
/// case ends UNVERIFIED instead of reporting a degraded fixture that was never
/// observed.
fn read_slot_state(
    desktop: &SystemDesktop,
    window_id: WindowId,
    live_frame: Rect,
    slot_rect: Rect,
    screen: Rect,
    config: &LayoutConfig,
) -> Result<WindowTileState, ProbeFailure> {
    let mut last_error = None;
    for attempt in 0..SLOT_LIMIT_ATTEMPTS {
        match desktop.size_limits(window_id) {
            Ok(limits) => {
                return Ok(evaluate_window_state_with_frame(
                    limits,
                    Some(live_frame),
                    slot_rect,
                    screen,
                    config,
                ));
            }
            Err(error) => last_error = Some(error),
        }
        if attempt + 1 < SLOT_LIMIT_ATTEMPTS {
            pump_main_loop(SLOT_LIMIT_INTERVAL);
        }
    }
    let reason = last_error.map_or_else(|| "unknown".to_string(), |error| error.to_string());
    probe_log!(
        "real_daemon_slot_drag_slot_limits_unreadable window:{} after:{SLOT_LIMIT_ATTEMPTS} pumped attempts reason:{reason}",
        window_id.0
    );
    Err(ProbeFailure::Unverified(format!(
        "Slot Drag Slot #{} limits stayed unreadable after {SLOT_LIMIT_ATTEMPTS} pumped attempts; \
         last read: {reason}",
        window_id.0
    )))
}

fn describe_slots(slots: &[SlotObservation], focus: WindowId, focus_slot: usize) -> String {
    let rows = slots
        .iter()
        .map(|slot| {
            let live = format!(
                "{:.1},{:.1} {:.1}x{:.1}",
                slot.live_frame.origin.x,
                slot.live_frame.origin.y,
                slot.live_frame.size.width,
                slot.live_frame.size.height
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

/// The Slot Drag Handle is now a layer inside the daemon's Underlay panel, so
/// it has no window size to discover. Rebuild the same inputs the daemon used:
/// the current space tree, the focused tiled WindowID and the owner display's
/// visible frame.
fn slot_handle_placement_from_tree(
    desktop: &SystemDesktop,
    tree_response: &str,
    focused: WindowId,
) -> Result<SlotDragHandlePlacement, ProbeFailure> {
    let (space, tree) = container_tree_from_response(tree_response)?;
    let display = display_for_tree(desktop, &tree)?;
    SlotDragState::handle_placement(
        space,
        &tree,
        spool_domain::FocusOwner::Tiling(focused),
        display.visible_frame,
        InteractionPresentationSpec::default(),
    )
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
    /// A point inside the panel's input shape: the panel itself wins.
    Panel,
    /// A point outside the shape: any window but the panel wins.
    AnythingElse,
}

/// Whether `hit` already reflects the committed input shape.
fn hit_is_settled(window_number: isize, expected: ExpectedHit, hit: isize) -> bool {
    match expected {
        ExpectedHit::Panel => hit == window_number,
        ExpectedHit::AnythingElse => hit != window_number,
    }
}

/// Whether WindowServer has committed the Underlay panel state the probe
/// installed: the panel is not reported off screen, and the hit test agrees
/// with the expected shape.
///
/// `windowserver_is_onscreen` is `None` while the window is absent from the
/// CoreGraphics list or unreadable; only an explicit `false` blocks the read.
fn panel_read_settled(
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

/// Whether the probe process owns the AppKit frontmost slot.
///
/// `NSWindow.windowNumber(at:)` only performs a geometric WindowServer hit test
/// while the calling application is frontmost. A non-front caller is answered
/// with the frontmost application's key window for every point, so an
/// underlay-contract read issued then measures a foreign window and reports a
/// z-order regression the product does not have.
fn probe_is_frontmost() -> bool {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .is_some_and(|application| application.processIdentifier() == std::process::id() as i32)
}

/// The application currently frontmost, named for a refusal message.
fn frontmost_application() -> (i32, Option<String>) {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|application| {
            (
                application.processIdentifier(),
                application.localizedName().map(|name| name.to_string()),
            )
        })
        .unwrap_or((-1, None))
}

/// Put the probe in front and prove it, because the underlay contract's
/// WindowServer hit tests are only truthful for the frontmost application.
///
/// The standalone AppKit repro that pinned this defect needed the `.regular`
/// activation policy; the probe normally runs as an `.accessory` app. Failing
/// to become frontmost is a failure, never a silent read of another
/// application's window.
///
/// Returns the process that was frontmost before the probe took the front, so
/// [`restore_previous_frontmost`] can hand it back: a probe left frontmost
/// keeps the fixture helper from taking the front, which makes the later
/// capability self-check and focus facts measure the wrong application.
fn activate_probe_for_windowserver_reads(
    marker: MainThreadMarker,
) -> Result<Option<i32>, ProbeFailure> {
    let own_pid = std::process::id() as i32;
    let previous = frontmost_application().0;
    let previous = (previous > 0 && previous != own_pid).then_some(previous);
    let application = NSApplication::sharedApplication(marker);
    if !application.setActivationPolicy(NSApplicationActivationPolicy::Regular) {
        return Err(ProbeFailure::Failed(
            "the system probe could not take the regular activation policy its underlay hit \
             tests need"
                .into(),
        ));
    }
    // `NSRunningApplication.activate` (even with the deprecated ignoring flag)
    // returned false and left the previous application frontmost on macOS 27;
    // the `NSApplication` activation entry point is what actually takes the
    // front for this bundle-less probe.
    #[allow(deprecated)]
    application.activateIgnoringOtherApps(true);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if probe_is_frontmost() {
            return Ok(previous);
        }
        if Instant::now() >= deadline {
            let (pid, name) = frontmost_application();
            return Err(ProbeFailure::Failed(format!(
                "the underlay contract must run while the system probe is frontmost, but \
                 {name:?} (pid {pid}) is; NSWindow.windowNumber(at:) only runs a geometric hit \
                 test for the frontmost application, so this run cannot assert the underlay \
                 input shape"
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

/// Hand the front back to the application that had it before the hit tests, and
/// return to the accessory policy the probe launched with.
///
/// This is not cosmetic: macOS's cooperative activation lets an application
/// reclaim the front from the process that just took it, but it does not let
/// the probe hand the front to a third application. Leaving the probe active
/// therefore starves the fixture helper that launches next.
fn restore_previous_frontmost(
    marker: MainThreadMarker,
    previous: Option<i32>,
) -> Result<(), ProbeFailure> {
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    if let Some(previous) = previous
        && let Some(previous_application) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(previous)
    {
        let _ = previous_application.activateWithOptions(NSApplicationActivationOptions::empty());
        let deadline = Instant::now() + Duration::from_secs(1);
        while probe_is_frontmost() && Instant::now() < deadline {
            pump_main_loop(Duration::from_millis(50));
        }
    }
    if probe_is_frontmost() {
        return Err(ProbeFailure::Failed(
            "the underlay contract could not hand the front back to the application that had \
             it; a probe left frontmost keeps the fixture helper from taking the front"
                .into(),
        ));
    }
    Ok(())
}

/// The on-screen rectangles that out-stack the probe's `BelowNormal(-1)` panel.
///
/// Once the caller is frontmost, `NSWindow.windowNumber(at:)` is a geometric
/// WindowServer hit test across the whole desktop, not a query scoped to this
/// application: a `BelowNormal` panel loses to every window at
/// `NSNormalWindowLevel` or above that covers the point. ADR-0038 accepts
/// exactly that ("handles reachable only on uncovered pixels"), so the probe's
/// synthetic handles have to sit on pixels no such window covers.
fn hit_test_cover_rects(own_process: ProcessId) -> Result<Vec<Rect>, ProbeFailure> {
    let windows = SystemDesktop::new()
        .on_screen_window_records()
        .map_err(|error| {
            ProbeFailure::Failed(format!(
                "read on-screen windows for underlay handle placement: {error}"
            ))
        })?;
    let cover_level = (NSNormalWindowLevel - 1) as i32;
    Ok(windows
        .into_iter()
        .filter(|window| window.pid != own_process && window.layer.raw() >= cover_level)
        .filter_map(|window| window.cg_bounds)
        .collect())
}

/// Whether two half-open rectangles overlap.
fn rects_overlap(left: Rect, right: Rect) -> bool {
    left.origin.x < right.origin.x + right.size.width
        && right.origin.x < left.origin.x + left.size.width
        && left.origin.y < right.origin.y + right.size.height
        && right.origin.y < left.origin.y + left.size.height
}

/// Every candidate origin along one axis: a fixed grid, plus the far edge so a
/// strip shorter than the step is still searched.
fn scan_axis(origin: f64, extent: f64, size: f64, step: f64) -> impl Iterator<Item = f64> {
    let last = origin + extent - size;
    let mut positions = Vec::new();
    if size > 0.0 && extent >= size {
        let mut position = origin;
        while position <= last {
            positions.push(position);
            position += step;
        }
        if positions
            .last()
            .is_none_or(|value| (value - last).abs() > f64::EPSILON)
        {
            positions.push(last);
        }
    }
    positions.into_iter()
}

/// The first rectangle of `width`x`height` inside `bounds`, scanning from the
/// bounds' top-left, that overlaps neither `blocked` nor `occupied`.
fn find_uncovered_rect(
    bounds: Rect,
    width: f64,
    height: f64,
    blocked: &[Rect],
    occupied: &[Rect],
) -> Option<Rect> {
    // 8 pt keeps every free interval at least as wide as either handle on the
    // grid (the Slot Drag Handle is 24x18, the Split Handle 8x64) while keeping
    // the scan bounded.
    const STEP: f64 = 8.0;
    for y in scan_axis(bounds.origin.y, bounds.size.height, height, STEP) {
        for x in scan_axis(bounds.origin.x, bounds.size.width, width, STEP) {
            let candidate = Rect::new(x, y, width, height);
            if blocked
                .iter()
                .chain(occupied.iter())
                .all(|rect| !rects_overlap(candidate, *rect))
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// The first uncovered pixel rect for one synthetic handle, or a failure that
/// names why the contract cannot be asserted truthfully.
fn place_uncovered_handle(
    bounds: Rect,
    width: f64,
    height: f64,
    blocked: &[Rect],
    occupied: &[Rect],
    label: &str,
) -> Result<Rect, ProbeFailure> {
    find_uncovered_rect(bounds, width, height, blocked, occupied).ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "the underlay {label} has no uncovered pixel in the display visible frame \
             {bounds:?}: {} on-screen window(s) at or above normal level cover it. ADR-0038 \
             only makes handles reachable on pixels no window covers, so the probe has no \
             truthful placement to assert.",
            blocked.len()
        ))
    })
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

/// Wait for a WindowServer-committed panel hit test, reading the panel's
/// on-screen fact through its presenter (a borrowed reader, so callers keep
/// mutating their presenters between rounds). One helper serves the Underlay
/// contract (`verify_underlay_contract`) and the Overlay slot contract
/// (`verify_overlay_slot_contract`).
fn wait_for_panel_hit_with<T>(
    marker: MainThreadMarker,
    presenter: &T,
    window_number: isize,
    rect: Rect,
    primary_height: f64,
    expected: ExpectedHit,
    label: &str,
) -> Result<(), ProbeFailure>
where
    T: PanelHitFacts,
{
    wait_for_panel_hit(
        marker,
        &mut || presenter.windowserver_is_onscreen(window_number),
        window_number,
        rect,
        primary_height,
        expected,
        label,
    )
}

/// The on-screen fact one resident panel reports, keyed by window number.
trait PanelHitFacts {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool>;
}

impl PanelHitFacts for spool_platform::SystemUnderlay {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool> {
        self.panel_attributes()
            .iter()
            .find(|attributes| attributes.window_number == window_number)
            .and_then(|attributes| attributes.windowserver_is_onscreen)
    }
}

impl PanelHitFacts for SystemInteraction {
    fn windowserver_is_onscreen(&self, window_number: isize) -> Option<bool> {
        self.overlay_panel_facts()
            .iter()
            .find(|panel| panel.window_number == window_number)
            .and_then(|panel| panel.windowserver_is_onscreen)
    }
}

/// Wait for WindowServer to commit a panel's frame and input shape that the
/// preceding presentation pass installed, then assert the hit test at `rect`.
///
/// `NSWindow.windowNumber(at:)` is answered by the WindowServer, so reading it
/// in the same run loop turn as `orderFrontRegardless` or a shape install can
/// observe the previous frame. Pumping the main loop between bounded attempts
/// is the minimum wait that makes the read truthful: a fixed sleep would be
/// both slower and no more correct, and skipping the assertion would hide a
/// real shape regression.
///
/// The WindowServer only runs that geometric hit test for the frontmost
/// application; a non-front caller gets the frontmost application's key window
/// for every point. A read without the probe in front is therefore refused
/// loudly instead of silently measuring a foreign window.
fn wait_for_panel_hit(
    marker: MainThreadMarker,
    onscreen: &mut dyn FnMut() -> Option<bool>,
    window_number: isize,
    rect: Rect,
    primary_height: f64,
    expected: ExpectedHit,
    label: &str,
) -> Result<(), ProbeFailure> {
    if !probe_is_frontmost() {
        let (pid, name) = frontmost_application();
        return Err(ProbeFailure::Failed(format!(
            "panel probe: {label} would read the WindowServer while {name:?} \
             (pid {pid}) is frontmost; only the frontmost application gets a geometric \
             NSWindow.windowNumber(at:) answer, so this read is refused instead of measuring \
             another application's window"
        )));
    }
    let mut last_hit = 0;
    let mut last_onscreen = None;
    let settled = retry_settled(
        OVERLAY_HIT_ATTEMPTS,
        || {
            last_onscreen = onscreen();
            last_hit = hit_test_at(marker, rect, primary_height);
            panel_read_settled(window_number, expected, last_onscreen, last_hit).then_some(())
        },
        || pump_main_loop(OVERLAY_HIT_INTERVAL),
    );
    if settled.is_some() {
        return Ok(());
    }
    let expectation = match expected {
        ExpectedHit::Panel => format!("panel #{window_number}"),
        ExpectedHit::AnythingElse => format!("any window other than panel #{window_number}"),
    };
    Err(ProbeFailure::Failed(format!(
        "panel probe: {label} at {:?} expected {expectation}, got window #{last_hit} \
         after {OVERLAY_HIT_ATTEMPTS} pumped attempts
         (panel #{window_number} windowserver_is_onscreen={last_onscreen:?})",
        center(rect)
    )))
}

/// The per-Space Underlay contract: one resident `BelowNormal(1)` panel that
/// draws backdrop bands and every handle, and installs an input shape equal to
/// the handle rectangles only.
///
/// Layer counts, the installed shape, the resident-pause behaviour and the
/// window facts are deterministic AppKit reads. The hit tests are answered by
/// the WindowServer and are the only part that proves the private shape really
/// takes effect on a `BelowNormal` window; they need a live GUI session and
/// they need this process to be frontmost (see
/// [`activate_probe_for_windowserver_reads`]). `run_probe` therefore calls this
/// before the fixture activates its helper.
pub(super) fn verify_underlay_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("underlay contract needs the main thread".into()))?;
    let presentation = spool_domain::InteractionPresentationSpec::default();
    let mut underlay = spool_platform::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        presentation,
        true,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create underlay probe: {error}")))?;
    let displays = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read underlay probe displays: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("underlay probe found no display showing a Space".into())
        })?;
    let space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("underlay probe display had no current Space".into())
    })?;
    // A `BelowNormal` panel only wins the WindowServer hit test on pixels no
    // Normal window covers (ADR-0038). A fixed screen offset can sit under the
    // user's browser or editor, which would make the contract report a z-order
    // failure the product does not have; the synthetic handles are therefore
    // placed on uncovered pixels of the display actually showing the Space.
    // The Slot Drag Handle is not a member of this panel any more (ADR-0043,
    // ticket 02): the Floating Overlay carries it, see
    // `verify_overlay_slot_contract`.
    let own_process = ProcessId(std::process::id() as i32);
    let covers = hit_test_cover_rects(own_process)?;
    let split_handle = place_uncovered_handle(
        display.visible_frame,
        8.0,
        64.0,
        &covers,
        &[],
        "Split Handle",
    )?;
    let split_placement = SplitHandlePlacement {
        split_id: spool_domain::NodeId(1),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: split_handle,
        parent_rect: display.visible_frame,
        available_length: display.visible_frame.size.width,
    };
    // Bands and handles travel through the same panel; a band that covers the
    // handles keeps the panel frame large enough to draw them.
    let band = BackdropSurface {
        key: BackdropSurfaceKey::Window(WindowId(1)),
        state: spool_domain::BackdropState::Focus,
        rect: display.visible_frame,
        corner_radius: 16.0,
    };
    // Engine-space union of the band and every handle: the expected panel frame.
    let union = |rects: &[Rect]| -> Option<Rect> {
        let mut rects = rects.iter().copied();
        let first = rects.next()?;
        Some(rects.fold(first, |left, right| {
            let x = left.origin.x.min(right.origin.x);
            let y = left.origin.y.min(right.origin.y);
            let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
            let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
            Rect::new(x, y, max_x - x, max_y - y)
        }))
    };
    let expected_panel_frame = union(&[band.rect, split_handle])
        .ok_or_else(|| ProbeFailure::Failed("underlay contract fixture had no members".into()))?;
    // The installed shape is expressed against the PANEL, not the display:
    // `ShapeModel::desired` subtracts the panel frame, and the panel is the
    // union of the band and every handle. Localising against `display.frame`
    // instead differs by the menu-bar inset whenever the band is the visible
    // frame (31pt on a standard menu bar), which is exactly what silently
    // broke this assertion after 0f226a7f.
    let local = |rect: Rect| {
        Rect::new(
            rect.origin.x - expected_panel_frame.origin.x,
            rect.origin.y - expected_panel_frame.origin.y,
            rect.size.width,
            rect.size.height,
        )
    };
    let show_handles = |underlay: &mut spool_platform::SystemUnderlay| {
        underlay.present(Some(space), std::slice::from_ref(&band));
        underlay.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));
    };

    show_handles(&mut underlay);
    let attributes = underlay.panel_attributes();
    let [panel] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "underlay probe expected one resident panel, got {}",
            attributes.len()
        )));
    };
    if !panel.is_visible
        || panel.ignores_mouse_events
        || !panel.nonactivating_panel
        || !panel.becomes_key_only_if_needed
        || !panel.accepts_first_mouse
        || !panel.transient
        || panel.can_join_all_spaces
        || !panel.ignores_cycle
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay panel window contract mismatch: {panel:?}"
        )));
    }
    if panel.level != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "the underlay panel must sit below normal windows, got level {}",
            panel.level
        )));
    }
    if panel.input_shape_rects != [local(split_handle)]
        || panel.handle_layer_count != 1
        || panel.layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay shape/layer mismatch: bands={} handles={} shape={:?} expected={:?}",
            panel.layer_count,
            panel.handle_layer_count,
            panel.input_shape_rects,
            [local(split_handle)]
        )));
    }
    // The shape above is only meaningful if it was installed on the panel we
    // computed it against. Pin the panel frame to that union so a panel on the
    // wrong display, or one sized without a member, fails here instead of
    // letting a drift hide inside a coincidentally-matching shape.
    if (panel.frame.origin.x - expected_panel_frame.origin.x).abs() > 0.5
        || (panel.frame.origin.y - expected_panel_frame.origin.y).abs() > 0.5
        || (panel.frame.size.width - expected_panel_frame.size.width).abs() > 0.5
        || (panel.frame.size.height - expected_panel_frame.size.height).abs() > 0.5
    {
        return Err(ProbeFailure::Failed(format!(
            "underlay panel frame {:?} is not the member union {:?}",
            panel.frame, expected_panel_frame
        )));
    }
    let window_number = panel.window_number;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;

    // Pause keeps the panel resident and drops handles plus the shape; resume
    // repopulates the same panel without a rebuild.
    underlay.clear_interaction_presentation();
    let attributes = underlay.panel_attributes();
    let [paused] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "clearing handle input dropped the resident panel".into(),
        ));
    };
    if !paused.input_shape_rects.is_empty()
        || paused.handle_layer_count != 0
        || paused.window_number != window_number
    {
        return Err(ProbeFailure::Failed(format!(
            "paused underlay must stay resident and click-through: {paused:?}"
        )));
    }
    show_handles(&mut underlay);
    let attributes = underlay.panel_attributes();
    let [resumed] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "resuming handle input lost the resident panel".into(),
        ));
    };
    if resumed.window_number != window_number
        || resumed.input_shape_rects != [local(split_handle)]
        || resumed.handle_layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "resume rebuilt or mis-shaped the underlay panel: {resumed:?}"
        )));
    }

    // A handle the band does not contain grows the panel; a band rectangle
    // never joins the shape.
    let outside_handle = Rect::new(
        display.frame.origin.x + 700.0,
        display.frame.origin.y + 600.0,
        8.0,
        64.0,
    );
    let outside_split = SplitHandlePlacement {
        split_id: spool_domain::NodeId(2),
        left_child_index: 0,
        orientation: SplitOrientation::Vertical,
        handle_rect: outside_handle,
        parent_rect: display.visible_frame,
        available_length: display.visible_frame.size.width,
    };
    underlay
        .update_split_handles_for_space(space, &[split_placement.clone(), outside_split.clone()]);
    let attributes = underlay.panel_attributes();
    let [grown] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "adding a Split Handle changed the panel count".into(),
        ));
    };
    if grown.input_shape_rects != [local(split_handle), local(outside_handle)]
        || grown.handle_layer_count != 2
    {
        return Err(ProbeFailure::Failed(format!(
            "adding a Split Handle did not grow the shape: {grown:?}"
        )));
    }
    let contains_handle = grown.frame.origin.x <= outside_handle.origin.x
        && grown.frame.origin.y <= outside_handle.origin.y
        && grown.frame.origin.x + grown.frame.size.width
            >= outside_handle.origin.x + outside_handle.size.width
        && grown.frame.origin.y + grown.frame.size.height
            >= outside_handle.origin.y + outside_handle.size.height;
    if !contains_handle {
        return Err(ProbeFailure::Failed(format!(
            "the panel frame {:?} does not contain the handle {outside_handle:?}",
            grown.frame
        )));
    }
    underlay.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));

    let outside = Rect::new(
        display.frame.origin.x + 900.0,
        display.frame.origin.y + 150.0,
        1.0,
        1.0,
    );
    // Every check below is answered by WindowServer. `show_handles` presented
    // and installed the shape in this same run loop turn, so the surface may
    // not be committed yet; each assertion waits for its own commit. In-shape
    // handles are asserted first so the shared commit is proven before the
    // pass-through points are read.
    //
    // The panel is now ordered in, which is what lets this process actually
    // become frontmost; activate only here, so the WindowServer hit tests below
    // run for the frontmost app instead of returning another app's key window.
    // Each hit test reads the presenter's on-screen fact through a scoped
    // borrow, so the mutation steps between rounds re-borrow freely.
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::Panel,
        "the Split Handle center",
    )?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        outside,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point outside every handle",
    )?;
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        display.visible_frame,
        primary_height,
        ExpectedHit::AnythingElse,
        "the band rectangle",
    )?;

    // Removing the boundary must shrink the shape in the same pass.
    underlay.update_split_handles_for_space(space, &[]);
    let attributes = underlay.panel_attributes();
    let [shrunk] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "removing every Split Handle dropped the resident panel".into(),
        ));
    };
    if !shrunk.input_shape_rects.is_empty() || shrunk.handle_layer_count != 0 {
        return Err(ProbeFailure::Failed(format!(
            "removing the Split Handle left a stale shape: {shrunk:?}"
        )));
    }
    wait_for_panel_hit_with(
        marker,
        &underlay,
        window_number,
        split_handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the removed Split Handle center",
    )?;
    // Every WindowServer read above needed the probe frontmost; hand the front
    // back before the fixture launches and activates its helper.
    restore_previous_frontmost(marker, previous_frontmost)?;

    // Fail closed: a presenter told the capability is unavailable keeps
    // painting bands, draws no handle, installs no shape, and takes no clicks.
    let mut disabled = spool_platform::SystemUnderlay::new_with_handles(
        BackdropPresentationSpec::default(),
        presentation,
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create disabled underlay: {error}")))?;
    disabled.present(Some(space), std::slice::from_ref(&band));
    disabled.update_split_handles_for_space(space, std::slice::from_ref(&split_placement));
    let attributes = disabled.panel_attributes();
    let [disabled] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(
            "the disabled presenter lost its band panel".into(),
        ));
    };
    if disabled.handle_layer_count != 0
        || !disabled.input_shape_rects.is_empty()
        || !disabled.ignores_mouse_events
        || disabled.layer_count != 1
    {
        return Err(ProbeFailure::Failed(format!(
            "an unavailable input shape must fail closed: {disabled:?}"
        )));
    }

    underlay.retain_handle_spaces(&BTreeSet::new());
    underlay.retain_handle_spaces(&BTreeSet::new());
    if !underlay.panel_attributes().is_empty() {
        return Err(ProbeFailure::Failed(
            "retiring the Known Space set kept an underlay panel".into(),
        ));
    }
    probe_log!(
        "underlay_contract=pass window:{window_number} space:{} level:below_normal \
         shape_hit:true handle_only_shape:true band_passthrough:true empty_shape_passthrough:true \
         resident_pause:true fail_closed:true",
        space.0
    );
    Ok(())
}

/// The Slot Drag Handle's Overlay contract (ADR-0043 §4, ticket 02): the
/// Floating panel draws the resident handle layer only while the daemon's
/// reveal verdict says so, and the input shape is then exactly the handle's
/// visible rectangles — every other pixel of the full-screen panel passes
/// through. Hidden, the panel returns to fully click-through.
///
/// The structural reads (layer hidden/visible, installed shape, mouse
/// transparency, residency) are deterministic AppKit facts; the WindowServer
/// hit tests need a live GUI session and the frontmost probe (same rules as
/// `verify_underlay_contract`).
pub(super) fn verify_overlay_slot_contract() -> Result<(), ProbeFailure> {
    let marker = MainThreadMarker::new().ok_or_else(|| {
        ProbeFailure::Failed("overlay slot contract needs the main thread".into())
    })?;
    let presentation = InteractionPresentationSpec::default();
    let mut overlay = SystemInteraction::new_with_handles(
        presentation,
        BackdropPresentationSpec::default(),
        true,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create overlay slot probe: {error}")))?;
    let displays = SystemDesktop::new().displays().map_err(|error| {
        ProbeFailure::Failed(format!("read overlay slot probe displays: {error}"))
    })?;
    let display = displays
        .iter()
        .find(|display| display.current_space.is_some())
        .ok_or_else(|| {
            ProbeFailure::Failed("overlay slot probe found no display showing a Space".into())
        })?;
    let space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("overlay slot probe display had no current Space".into())
    })?;
    let own_process = ProcessId(std::process::id() as i32);
    let covers = hit_test_cover_rects(own_process)?;
    let handle = place_uncovered_handle(
        display.visible_frame,
        presentation.slot_drag_handle.hit_size.0,
        presentation.slot_drag_handle.hit_size.1,
        &covers,
        &[],
        "Slot Drag Handle",
    )?;
    let hidden_placement = SlotDragHandlePlacement {
        space_id: space,
        source_slot: 0,
        source_window: WindowId(1),
        slot_rect: display.visible_frame,
        handle_rect: handle,
        visible_rects: vec![handle],
        revealed: false,
    };
    let revealed_placement = SlotDragHandlePlacement {
        revealed: true,
        ..hidden_placement.clone()
    };

    // Hidden first: the panel must never accept clicks before a reveal.
    overlay.update_slot_drag_handle_for_space(space, Some(hidden_placement.clone()));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "overlay slot probe expected one resident panel, got {}",
            facts.len()
        )));
    };
    if panel.window_number <= 0
        || !panel.is_visible
        || !panel.ignores_mouse_events
        || !panel.input_shape_rects.is_empty()
        || panel
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.revealed)
        || panel.visible_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "the hidden Slot Drag Handle must leave the Overlay fully click-through: {panel:?}"
        )));
    }
    let idle_proxies = ProxyInventory::default();
    let idle_presented = BTreeSet::new();
    let violations = layer_violations(&LayerFacts {
        space: SpaceLayerFacts {
            space,
            underlay: None,
            overlay: Some(panel),
            expected: ExpectedMembers::default(),
            slot_handle_revealed: false,
        },
        proxies: &idle_proxies,
        presented: &idle_presented,
    });
    if !violations.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "the Overlay with a hidden Slot Drag Handle is not idle: {violations:?}"
        )));
    }

    // Revealed: the handle layer shows and the shape installs over the visible
    // rectangles. The installed shape is window-local against the display
    // frame (the Overlay panel covers the owner display).
    // The Overlay panel's shape is expressed against the display frame (the
    // panel covers the owner display): a pure origin translation.
    let local_shape = vec![Rect::new(
        handle.origin.x - display.frame.origin.x,
        handle.origin.y - display.frame.origin.y,
        handle.size.width,
        handle.size.height,
    )];
    overlay.update_slot_drag_handle_for_space(space, Some(revealed_placement.clone()));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "revealing the Slot Drag Handle lost the resident panel: {}",
            facts.len()
        )));
    };
    if panel.ignores_mouse_events
        || panel.input_shape_rects != local_shape
        || panel
            .slot_handle
            .as_ref()
            .is_none_or(|handle| !handle.revealed)
    {
        return Err(ProbeFailure::Failed(format!(
            "the revealed Slot Drag Handle must install its visible shape: \
             shape={:?} expected={local_shape:?} panel={panel:?}",
            panel.input_shape_rects
        )));
    }

    // The WindowServer hit test: the revealed handle pixel is answered by the
    // Overlay panel; a pixel outside the handle still passes through.
    let previous_frontmost = activate_probe_for_windowserver_reads(marker)?;
    let primary_height = NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height;
    let outside = Rect::new(
        display.frame.origin.x + display.frame.size.width - 8.0,
        display.frame.origin.y + display.frame.size.height - 8.0,
        4.0,
        4.0,
    );
    let window_number = panel.window_number;
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        handle,
        primary_height,
        ExpectedHit::Panel,
        "the revealed Slot Drag Handle center",
    )?;
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        outside,
        primary_height,
        ExpectedHit::AnythingElse,
        "a point outside the revealed handle",
    )?;

    // Hidden again: the shape is gone and the panel is click-through on the
    // same pixel that was just captured.
    overlay.update_slot_drag_handle_for_space(space, Some(hidden_placement));
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(
            "hiding the Slot Drag Handle lost the resident panel".into(),
        ));
    };
    if !panel.ignores_mouse_events
        || !panel.input_shape_rects.is_empty()
        || panel
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.revealed)
    {
        return Err(ProbeFailure::Failed(format!(
            "the hidden Slot Drag Handle must uninstall its shape again: {panel:?}"
        )));
    }
    wait_for_panel_hit_with(
        marker,
        &overlay,
        window_number,
        handle,
        primary_height,
        ExpectedHit::AnythingElse,
        "the hidden Slot Drag Handle center",
    )?;
    restore_previous_frontmost(marker, previous_frontmost)?;

    // Fail closed: a presenter told the capability is unavailable keeps
    // drawing decorations but never shows the handle, installs no shape, and
    // takes no clicks — even when the daemon would reveal it (ADR-0043, the
    // Overlay counterpart of the Underlay probe's disabled presenter).
    let mut disabled = SystemInteraction::new_with_handles(
        presentation,
        BackdropPresentationSpec::default(),
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create disabled overlay: {error}")))?;
    disabled.update_slot_drag_handle_for_space(space, Some(revealed_placement));
    let facts = disabled.overlay_panel_facts();
    let [disabled] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(
            "the disabled overlay presenter lost its panel".into(),
        ));
    };
    if !disabled.ignores_mouse_events
        || !disabled.input_shape_rects.is_empty()
        || disabled
            .slot_handle
            .as_ref()
            .is_some_and(|handle| handle.revealed)
        || disabled.visible_layer_count != 0
    {
        return Err(ProbeFailure::Failed(format!(
            "an unavailable input shape must fail closed on the Overlay: {disabled:?}"
        )));
    }

    // Retire the Known Space set: the resident overlay goes away.
    overlay.retain_overlay_spaces(&BTreeSet::new());
    if !overlay.overlay_panel_facts().is_empty() {
        return Err(ProbeFailure::Failed(
            "retiring the Known Space set kept an overlay panel".into(),
        ));
    }
    probe_log!(
        "overlay_slot_contract=pass window:{window_number} space:{} revealed_shape:true \
         outside_passthrough:true hidden_passthrough:true resident_window:true fail_closed:true",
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
    // A band-only presenter is the explicit "input shape unavailable" form.
    // `SystemUnderlay::new` probes the live capability and enables handles when
    // it is supported, so it does not model this fail-closed path: the panel
    // would take clicks and this contract would never hold on a host where the
    // private shape works. The handle-bearing presenter is covered by
    // `verify_underlay_contract`.
    let mut underlay = spool_platform::SystemUnderlay::new_with_handles(
        presentation,
        InteractionPresentationSpec::default(),
        false,
        None,
    )
    .map_err(|error| ProbeFailure::Failed(format!("create Slot Drag probe: {error}")))?;
    // A per-Space panel only orders in while its own Space is visible, and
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
    underlay.present(Some(space), &surfaces);
    let attributes = underlay.panel_attributes();
    let [panel] = attributes.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay probe expected one panel, got {}",
            attributes.len()
        )));
    };
    if panel.layer_count != surfaces.len() {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay probe expected {} layers, got {}",
            surfaces.len(),
            panel.layer_count
        )));
    }
    // A band-only presenter (no input-shape capability conclusion) must take no
    // clicks at all; the handle-bearing presenter is covered by
    // `verify_underlay_contract`.
    if !panel.is_visible
        || !panel.ignores_mouse_events
        || panel.handle_layer_count != 0
        || !panel.transient
        || panel.can_join_all_spaces
        || !panel.ignores_cycle
    {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay panel contract mismatch: {panel:?}"
        )));
    }
    let window_number = panel.window_number;
    let layer_keys = panel.layer_keys.clone();
    // Hover moves the active state between two existing targets. Stable keys
    // must reuse the same layers and the same panel window instead of
    // creating a new panel or new AppKit objects.
    let mut hovered = surfaces;
    hovered[1].state = BackdropState::DragTargetActive;
    hovered[2].state = BackdropState::DragTarget;
    underlay.present(Some(space), &hovered);
    let hovered_panels = underlay.panel_attributes();
    let [hovered_panel] = hovered_panels.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "hovering a different target changed the panel count: {}",
            hovered_panels.len()
        )));
    };
    if hovered_panel.window_number != window_number || hovered_panel.layer_keys != layer_keys {
        return Err(ProbeFailure::Failed(format!(
            "hovering a different target rebuilt the panel: window {window_number} -> {}, \
             layers {layer_keys:?} -> {:?}",
            hovered_panel.window_number, hovered_panel.layer_keys
        )));
    }
    underlay.present(Some(space), &[]);
    // An empty surface set hides the panel but keeps the window resident, so
    // the panel count stays and no layer is left drawing.
    let cleared = underlay.panel_attributes();
    if cleared
        .iter()
        .any(|panel| panel.is_visible || panel.layer_count != 0)
    {
        return Err(ProbeFailure::Failed(format!(
            "Slot Drag underlay panel kept drawing after cancellation: {cleared:?}"
        )));
    }
    // Idle invariant on the live facts: a resident panel with no members draws
    // zero layers, installs an empty input shape, and stays mouse-inert. The
    // panel window is still present, which is the part a screenshot cannot
    // distinguish from absence.
    let idle_proxies = ProxyInventory::default();
    let idle_presented = BTreeSet::new();
    for panel in &cleared {
        let violations = layer_violations(&LayerFacts {
            space: SpaceLayerFacts {
                space,
                underlay: Some(panel),
                overlay: None,
                expected: ExpectedMembers::default(),
                slot_handle_revealed: false,
            },
            proxies: &idle_proxies,
            presented: &idle_presented,
        });
        if !violations.is_empty() {
            return Err(ProbeFailure::Failed(format!(
                "the resident Underlay panel is not idle after cancellation: {violations:?}"
            )));
        }
    }
    probe_log!(
        "idle_underlay=pass space:{} panels:{} zero_visible_layers:true empty_input_shape:true resident_window:true",
        space.0,
        cleared.len()
    );
    // A border-only drag state belongs to the Floating overlay; the band must
    // not open an outline layer for it.
    let mut outline_only = spool_platform::SystemUnderlay::new(BackdropPresentationSpec::default())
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
    if outline_only.layer_count() != 0 {
        return Err(ProbeFailure::Failed(
            "the BelowNormal band painted a drag outline".into(),
        ));
    }
    probe_log!(
        "slot_drag_backdrop_contract=pass panels:1 layers:{} reused_on_hover:true \
         mouse_ignored:true transient:true ignores_cycle:true",
        layer_keys.len()
    );
    Ok(())
}

/// `ADR-0038 §2` at rest, on the real desktop: the resident Floating Overlay
/// draws zero layers, installs an empty input shape, and is mouse-transparent.
/// The probe drives the same empty presentation pass the daemon makes when no
/// gesture is active, so the assertion covers the production presenter, not a
/// synthetic fact set.
fn verify_idle_layer_contract() -> Result<(), ProbeFailure> {
    MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("the idle layer probe needs the main thread".into()))?;
    let space = SystemDesktop::new()
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("read idle layer probe displays: {error}")))?
        .iter()
        .find_map(|display| display.current_space)
        .ok_or_else(|| {
            ProbeFailure::Failed("the idle layer probe found no display showing a Space".into())
        })?;
    let mut overlay = SystemInteraction::new(InteractionPresentationSpec::default())
        .map_err(|error| ProbeFailure::Failed(format!("create idle overlay probe: {error}")))?;
    overlay.present_overlay_surfaces(Some(space), &[]);
    let facts = overlay.overlay_panel_facts();
    let [panel] = facts.as_slice() else {
        return Err(ProbeFailure::Failed(format!(
            "the idle overlay probe expected one resident panel, got {}",
            facts.len()
        )));
    };
    let proxies = ProxyInventory::default();
    let presented = BTreeSet::new();
    let violations = layer_violations(&LayerFacts {
        space: SpaceLayerFacts {
            space,
            underlay: None,
            overlay: Some(panel),
            expected: ExpectedMembers::default(),
            slot_handle_revealed: false,
        },
        proxies: &proxies,
        presented: &presented,
    });
    if !violations.is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "the Overlay is not idle after an empty presentation: {violations:?}"
        )));
    }
    probe_log!(
        "idle_overlay=pass space:{} window:{} visible_layers:{} input_shape:empty mouse_transparent:true resident_window:true",
        space.0,
        panel.window_number,
        panel.visible_layer_count
    );
    overlay.retain_overlay_spaces(&BTreeSet::new());
    Ok(())
}

fn probe_real_daemon_interactions(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    _pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
    profile_lifecycle: bool,
) -> Result<(), ProbeFailure> {
    verify_slot_drag_backdrop_contract()?;
    verify_idle_layer_contract()?;
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("split-handle-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| ProbeFailure::Failed(format!("create handle daemon dir: {error}")))?;
    fs::write(probe_root.join("config.toml"), "keys = []\n")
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

    // Handles are Underlay panel layers now, so their rectangles come from the
    // same tree geometry the daemon lays out, not from a window inventory.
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
        let dragged_profile = required_profile_ratios(&probe_root, profile_space, "handle edit")?;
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
        let reset_profile = required_profile_ratios(&probe_root, profile_space, "profile reset")?;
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
            || required_profile_ratios(&probe_root, profile_space, "undoReset")? != minimum_profile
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
        let persisted_set = required_profile_ratios(&probe_root, profile_space, "profile set")?;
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
            || required_profile_ratios(&probe_root, profile_space, "reset/undo")? != expected_set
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
        if required_profile_ratios(&probe_root, profile_space, "daemon restart")? != expected_set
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

/// The ratios the product has persisted for one Space, or `None` when it has
/// none.
///
/// The product never creates the store on its own: `SlotProfileStore::load`
/// reports "slot profile store missing; using defaults" for a missing file and
/// only a `save` writes it. A probe that requires the file to exist therefore
/// asserts behaviour the product does not have, so a missing store — or a
/// store without an entry for this Space — reads as `None`, the default
/// profile. Every other read or decode failure is missing evidence
/// (`UNVERIFIED`), never a pass and never a fabricated failure.
fn persisted_profile_ratios(root: &Path, space: SpaceId) -> Result<Option<Vec<f64>>, ProbeFailure> {
    let path = root.join("profiles.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ProbeFailure::Unverified(format!(
                "read profile store {}: {error}",
                path.display()
            )));
        }
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        ProbeFailure::Unverified(format!("decode profile store {}: {error}", path.display()))
    })?;
    let Some(profiles) = value.get("spaces").and_then(serde_json::Value::as_object) else {
        return Err(ProbeFailure::Unverified(format!(
            "profile store {} had no spaces object",
            path.display()
        )));
    };
    let Some(ratios) = profiles
        .get(&space.0.to_string())
        .and_then(serde_json::Value::as_array)
    else {
        return Ok(None);
    };
    let ratios = ratios
        .iter()
        .map(|ratio| {
            ratio.as_f64().ok_or_else(|| {
                ProbeFailure::Unverified(format!(
                    "profile store {} had a non-numeric ratio for Space {space:?}",
                    path.display()
                ))
            })
        })
        .collect::<Result<Vec<f64>, ProbeFailure>>()?;
    Ok(Some(ratios))
}

/// The effective persisted profile for a chain of `slots` leaves: the stored
/// ratios, or the product's default (`DEFAULT_SLOT_RATIO` per Slot) when it has
/// never written a store. Comparing the effective profile keeps "unchanged"
/// meaningful whether or not the product materialised the default file.
fn effective_profile_ratios(
    root: &Path,
    space: SpaceId,
    slots: usize,
) -> Result<Vec<f64>, ProbeFailure> {
    Ok(persisted_profile_ratios(root, space)?.unwrap_or_else(|| vec![DEFAULT_SLOT_RATIO; slots]))
}

/// The stored profile a lifecycle assertion requires; a missing store here is a
/// real failure because the step under test must have persisted it.
fn required_profile_ratios(
    root: &Path,
    space: SpaceId,
    context: &str,
) -> Result<Vec<f64>, ProbeFailure> {
    persisted_profile_ratios(root, space)?.ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "{context}: no persisted profile for Space {space:?} at {}",
            root.join("profiles.json").display()
        ))
    })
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
/// of the Spool-owned Slot Drag Handle, which hangs on the focused tiled
/// Slot's trailing edge just below its top edge.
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
        ExpectedHit, OverlayHitVerdict, ProbeFailure, classify_overlay_hit,
        effective_profile_ratios, find_uncovered_rect, hit_is_settled,
        layout_transition_animation_from_config, panel_read_settled, persisted_profile_ratios,
        place_uncovered_handle, rects_overlap, required_profile_ratios, retry_settled,
        slot_drag_fixture, unsettled_overlay_hit,
    };
    use spool_domain::{
        DEFAULT_SLOT_RATIO, ProcessId, Rect, SpaceId, Window, WindowId, WindowLayer,
    };

    #[test]
    fn an_underlay_handle_never_lands_on_a_window_that_out_stacks_the_panel() {
        let bounds = Rect::new(0.0, 25.0, 1000.0, 700.0);
        // The left 600 pt are a Normal window; anything the scan returns has to
        // clear it, because a BelowNormal panel loses the hit test there.
        let covered = Rect::new(0.0, 25.0, 600.0, 700.0);
        let handle = find_uncovered_rect(bounds, 24.0, 18.0, &[covered], &[])
            .expect("the right half is uncovered");
        assert!(!rects_overlap(handle, covered), "{handle:?}");
        assert!(bounds.contains_rect(handle), "{handle:?}");
        assert!(handle.origin.x >= 600.0, "{handle:?}");
    }

    #[test]
    fn a_second_handle_stays_clear_of_the_first() {
        let bounds = Rect::new(0.0, 0.0, 200.0, 200.0);
        let first = find_uncovered_rect(bounds, 24.0, 18.0, &[], &[]).expect("an empty frame");
        let second =
            find_uncovered_rect(bounds, 8.0, 64.0, &[], &[first]).expect("the frame is large");
        assert!(!rects_overlap(first, second), "{first:?} {second:?}");
    }

    #[test]
    fn a_fully_covered_visible_frame_is_a_loud_failure_not_a_guess() {
        let bounds = Rect::new(0.0, 25.0, 400.0, 300.0);
        let covered = Rect::new(0.0, 0.0, 400.0, 400.0);
        assert_eq!(
            find_uncovered_rect(bounds, 24.0, 18.0, &[covered], &[]),
            None
        );
        let error = place_uncovered_handle(bounds, 24.0, 18.0, &[covered], &[], "Slot Drag Handle")
            .expect_err("a covered frame must fail, not guess a pixel");
        assert!(
            matches!(error, ProbeFailure::Failed(ref text) if text.contains("no uncovered pixel")),
            "{error:?}"
        );
    }

    #[test]
    fn a_handle_larger_than_the_visible_frame_is_never_placed() {
        let bounds = Rect::new(0.0, 25.0, 10.0, 10.0);
        assert_eq!(find_uncovered_rect(bounds, 24.0, 18.0, &[], &[]), None);
    }

    #[test]
    fn overlay_hit_expectation_is_direction_sensitive() {
        assert!(hit_is_settled(42, ExpectedHit::Panel, 42));
        assert!(!hit_is_settled(42, ExpectedHit::Panel, 7));

        assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 7));
        assert!(hit_is_settled(42, ExpectedHit::AnythingElse, 0));
        assert!(!hit_is_settled(42, ExpectedHit::AnythingElse, 42));
    }

    #[test]
    fn an_overlay_reported_off_screen_never_counts_as_settled() {
        assert!(!panel_read_settled(42, ExpectedHit::Panel, Some(false), 42));
        assert!(!panel_read_settled(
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
            assert!(panel_read_settled(42, ExpectedHit::Panel, onscreen, 42));
            assert!(!panel_read_settled(42, ExpectedHit::Panel, onscreen, 7));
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

    /// The Slot Drag commit's expected presentation shape is derived from the
    /// animation switch the daemon loaded: default on, an explicit off/on
    /// overrides it, and an unreadable value is a failure rather than a silent
    /// default. Both shapes must never be accepted at once.
    #[test]
    fn the_slot_drag_commit_shape_follows_the_configured_animation_switch() {
        let root = profile_root("transition-default");
        std::fs::write(root.join("config.toml"), "keys = []\n").unwrap();
        assert!(
            layout_transition_animation_from_config(&root).unwrap(),
            "an absent key is the documented default (on)"
        );
        std::fs::remove_dir_all(&root).ok();

        let root = profile_root("transition-off");
        std::fs::write(
            root.join("config.toml"),
            "layoutTransitionAnimation = false\nkeys = []\n",
        )
        .unwrap();
        assert!(
            !layout_transition_animation_from_config(&root).unwrap(),
            "an explicit off selects the instant write shape"
        );
        std::fs::remove_dir_all(&root).ok();

        let root = profile_root("transition-on");
        std::fs::write(
            root.join("config.toml"),
            "layoutTransitionAnimation = true\nkeys = []\n",
        )
        .unwrap();
        assert!(layout_transition_animation_from_config(&root).unwrap());
        std::fs::remove_dir_all(&root).ok();

        let root = profile_root("transition-bad");
        std::fs::write(
            root.join("config.toml"),
            "layoutTransitionAnimation = maybe\nkeys = []\n",
        )
        .unwrap();
        assert!(
            layout_transition_animation_from_config(&root).is_err(),
            "an unreadable switch must fail, never silently default"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    fn profile_root(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("spool-probe-profile-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create profile test root");
        path
    }

    #[test]
    fn a_missing_profile_store_is_the_default_profile_not_a_failure() {
        // The product never creates the store on its own; the probe must read
        // its absence as the default profile, which is what RM-INPUT-001 hit.
        let root = profile_root("missing");
        let space = SpaceId(7);
        assert_eq!(persisted_profile_ratios(&root, space).unwrap(), None);
        assert_eq!(
            effective_profile_ratios(&root, space, 3).unwrap(),
            vec![DEFAULT_SLOT_RATIO; 3]
        );
        let error = required_profile_ratios(&root, space, "seed").unwrap_err();
        assert!(
            format!("{error:?}").contains("no persisted profile"),
            "{error:?}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_store_without_the_space_is_the_default_profile() {
        let root = profile_root("other-space");
        std::fs::write(root.join("profiles.json"), r#"{"spaces":{"1":[0.5]}}"#).unwrap();
        assert_eq!(persisted_profile_ratios(&root, SpaceId(7)).unwrap(), None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_stored_profile_reads_back_its_ratios() {
        let root = profile_root("stored");
        std::fs::write(root.join("profiles.json"), r#"{"spaces":{"7":[0.4,0.6]}}"#).unwrap();
        assert_eq!(
            persisted_profile_ratios(&root, SpaceId(7)).unwrap(),
            Some(vec![0.4, 0.6])
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_undecodable_profile_store_is_unverified_not_an_observed_change() {
        let root = profile_root("undecodable");
        std::fs::write(root.join("profiles.json"), b"not json").unwrap();
        let error = persisted_profile_ratios(&root, SpaceId(7)).unwrap_err();
        assert!(matches!(error, ProbeFailure::Unverified(_)), "{error:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_unreadable_profile_store_is_unverified_not_a_pass() {
        // A directory at the store path fails `read` with a non-NotFound error.
        let root = profile_root("unreadable");
        std::fs::create_dir(root.join("profiles.json")).unwrap();
        let error = persisted_profile_ratios(&root, SpaceId(7)).unwrap_err();
        assert!(
            matches!(error, ProbeFailure::Unverified(ref reason) if reason.contains("profiles.json")),
            "{error:?}"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
