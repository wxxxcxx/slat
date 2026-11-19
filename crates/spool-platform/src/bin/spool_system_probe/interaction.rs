use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use crate::focus_floating_probes::probe_engine;
use spool_domain::{ContainerNode, NodeId, ProcessId, SplitOrientation, WindowLayer};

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

/// The current Known Space's Tree. Every interaction read in this probe goes
/// through this projection, so the probe can never hit-test a Tree the engine
/// does not own.
fn projected_tree(engine: &EngineState) -> Result<&ContainerTree, ProbeFailure> {
    engine
        .current_space_view()
        .map(|view| view.tree())
        .ok_or_else(|| ProbeFailure::Failed("the probe engine has no current Known Space".into()))
}

/// Window rects of the current Known Space's Tree computed over `bounds`.
fn projected_layouts(
    engine: &EngineState,
    bounds: Rect,
) -> Result<Vec<(WindowId, Rect)>, ProbeFailure> {
    let tree = projected_tree(engine)?;
    let layouts = tree.compute_layout(bounds);
    tree.all_leaves()
        .into_iter()
        .map(|(node_id, window_id)| {
            let rect = layouts.get(&node_id).copied().ok_or_else(|| {
                ProbeFailure::Failed(format!(
                    "{window_id:?} has no container in the projected layout"
                ))
            })?;
            Ok((window_id, rect))
        })
        .collect()
}

fn projected_rect(
    placements: &[(WindowId, Rect)],
    window_id: WindowId,
) -> Result<Rect, ProbeFailure> {
    placements
        .iter()
        .find_map(|(candidate, rect)| (*candidate == window_id).then_some(*rect))
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "{window_id:?} has no container in the current Known Space"
            ))
        })
}

/// The ratio of `index`'s child in the current Known Space's root split.
fn projected_root_ratio(engine: &EngineState, index: usize) -> Result<f64, ProbeFailure> {
    projected_tree(engine)?
        .root()
        .and_then(|root| root.ratios().get(index).copied())
        .ok_or_else(|| {
            ProbeFailure::Failed("the current Known Space has no root ratio to read".into())
        })
}

pub(super) fn probe_drag_swap_and_overlays(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    display_frame: Rect,
    screen: Rect,
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 4 {
        return Err(ProbeFailure::Failed(format!(
            "drag probe needs three tree windows and one unrelated window, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c, unrelated) =
        (window_ids[0], window_ids[1], window_ids[2], window_ids[3]);
    let lane = Rect::new(
        screen.origin.x + 40.0,
        screen.origin.y + 80.0,
        (screen.size.width - 80.0).min(1_200.0),
        (screen.size.height - 160.0).min(600.0),
    );
    if lane.size.width < 1_000.0 || lane.size.height < 240.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame is too small for the drag lane: {screen:?}"
        )));
    }
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 20.0,
            bottom: 20.0,
            left: 20.0,
            right: 20.0,
        },
        gap: 16.0,
        min_container_size: spool_domain::Size::new(100.0, 100.0),
        ..LayoutConfig::default()
    };
    // The lane holds one equal three-child split installed through the public
    // behavior seam, so window rects and container identities come back from the
    // read-only projection while the probe owns no second ContainerTree. The shape
    // is explicit rather than dwindled: dwindle halves the lane, and the 278pt
    // children it produced sit below the helper windows' 320pt minimum width, so
    // the non-clamping writes below were refused and never read back.
    let mut engine = probe_engine(config);
    let leaves = [window_a, window_b, window_c]
        .iter()
        .enumerate()
        .map(|(index, window_id)| ContainerNode::leaf(NodeId(21 + index as u64), *window_id))
        .collect();
    engine.set_tree_root(Some(ContainerNode::split(
        NodeId(24),
        SplitOrientation::Horizontal,
        leaves,
        Some(vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
    )));
    let lane_placements = projected_layouts(&engine, lane)?;

    let writer = SystemWindowWriter::new();
    for (window_id, rect) in &lane_placements {
        writer
            .place(*window_id, *rect, false)
            .map_err(|error| ProbeFailure::Failed(format!("place drag helper: {error}")))?;
    }
    pump_main_loop(Duration::from_millis(250));

    let source_rect = projected_rect(&lane_placements, window_a)?;
    let source_point = center(source_rect);
    let standin_presentation = StandInPresentationSpec::default();
    let mut standin = SystemStandInPresenter::new(SystemDesktop::new(), standin_presentation)
        .map_err(ProbeFailure::Failed)?;
    standin.present(window_a, source_rect, StandInContent::IconOnly);
    pump_main_loop(Duration::from_millis(100));
    let standin_attributes = standin
        .window_attributes(window_a)
        .ok_or_else(|| ProbeFailure::Failed("drag probe stand-in attributes unavailable".into()))?;
    if (standin_attributes.corner_radius - standin_presentation.corner_radius).abs() > f64::EPSILON
        || !standin_attributes.masks_to_bounds
        || !standin_attributes.stretches_snapshot
        || !standin_attributes.snapshot_fills_bounds
    {
        return Err(ProbeFailure::Failed(format!(
            "drag probe stand-in presentation mismatch: {standin_attributes:?}"
        )));
    }
    let layer_order = desktop
        .window_ids_at(source_point)
        .map_err(|error| ProbeFailure::Failed(format!("drag target layer order: {error}")))?;
    let picked =
        tiled_window_in_layer_order(&layer_order, projected_tree(&engine)?).ok_or_else(|| {
            ProbeFailure::Failed("real layer order contained no current tree member".into())
        })?;
    if picked != window_a {
        return Err(ProbeFailure::Failed(format!(
            "drag target picked #{}, expected #{}; layer order={layer_order:?}",
            picked.0, window_a.0
        )));
    }
    probe_log!(
        "drag_target=layer_order tree_window:{} ignored_unrelated:{} spool_standin_present:true corner_radius:{:.1} clip:true stretch:true fill:true",
        picked.0,
        unrelated.0,
        standin_attributes.corner_radius
    );
    standin.dismiss(window_a);
    standin.dismiss(window_a);
    if standin.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "drag probe stand-in did not dismiss exactly once".into(),
        ));
    }

    let interaction_spec = spool_domain::InteractionPresentationSpec::default();
    let drop_zone_size = Size::new(
        interaction_spec.swap_drop_zone_width,
        interaction_spec.swap_drop_zone_height,
    );
    let mut interaction = SystemInteraction::new(interaction_spec).map_err(ProbeFailure::Failed)?;
    let placements = split_handle_placements(projected_tree(&engine)?, lane);
    if placements.len() < 2 {
        return Err(ProbeFailure::Failed(format!(
            "three-child split should expose two handles, got {}",
            placements.len()
        )));
    }
    interaction.update_split_handles(&placements);
    pump_main_loop(Duration::from_millis(150));
    let handle_attributes = interaction.split_handle_attributes();
    if handle_attributes.len() != placements.len()
        || handle_attributes.iter().any(|attributes| {
            !attributes.is_visible
                || attributes.ignores_mouse_events
                || attributes.level != 3
                || attributes.windowserver_is_onscreen != Some(true)
                || !attributes.nonactivating_panel
                || !attributes.accepts_first_mouse
                || attributes.tracking_area_count() == 0
                || attributes
                    .tracking_area_rects
                    .iter()
                    .any(|tracking| *tracking != attributes.content_bounds)
        })
    {
        return Err(ProbeFailure::Failed(format!(
            "split handle window attributes mismatch: {handle_attributes:?}; placements={placements:?}"
        )));
    }
    probe_log!(
        "split_handles=visible:{} level:3 tracking_areas:{}",
        handle_attributes.len(),
        handle_attributes
            .iter()
            .map(|attributes| attributes.tracking_area_count())
            .sum::<usize>()
    );

    let first_handle = &placements[0];
    let handle_start = center(first_handle.gap_rect);
    let handle_end = Point::new(handle_start.x + 120.0, handle_start.y);
    interaction.set_cursor(PointerCursor::for_handle(first_handle));
    let _cursor = NSCursor::currentCursor();
    if interaction.current_cursor() != PointerCursor::HorizontalResize {
        return Err(ProbeFailure::Failed(
            "split handle cursor did not switch to horizontal resize".into(),
        ));
    }
    let before_handle_events = pointer_events.lock().expect("pointer event lock").len();
    let handle_poster =
        post_mouse_sequence_async(handle_start, handle_end, handle_end, CGEventFlags::empty());
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseDown { .. })
    })?;
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseDragged { .. })
    })?;
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = handle_poster.join();
    let actual_handle_end = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("split drag pointer: {error}")))?;
    let mut handle_drag = SplitHandleDrag::default();
    if !handle_drag.begin(handle_start, &placements) {
        return Err(ProbeFailure::Failed(
            "real pointer down did not begin the split handle drag".into(),
        ));
    }
    let ratio_change = handle_drag.drag(actual_handle_end).ok_or_else(|| {
        ProbeFailure::Failed("real split handle drag produced no ratio delta".into())
    })?;
    let before_ratio = projected_root_ratio(&engine, 0)?;
    let min_size = projected_tree(&engine)?.config.min_container_size;
    engine.adjust_ratio(
        ratio_change.split_id,
        ratio_change.left_child_index,
        ratio_change.delta,
        min_size,
        ratio_change.parent_rect,
    );
    let after_ratio = projected_root_ratio(&engine, 0)?;
    if !after_ratio.is_finite() || after_ratio <= before_ratio || !handle_drag.end() {
        return Err(ProbeFailure::Failed(format!(
            "split ratio did not follow the real drag: {before_ratio} -> {after_ratio}"
        )));
    }
    probe_log!(
        "split_handle_drag=mouse_events ratio:{before_ratio:.3}->{after_ratio:.3} cursor:horizontal_resize"
    );

    interaction.update_split_handles(&placements);
    let drag_target = {
        let view = engine.current_space_view().ok_or_else(|| {
            ProbeFailure::Failed("the probe engine lost its current Known Space".into())
        })?;
        drag_target_at(
            view.tree(),
            view.layout_memory(),
            center(projected_rect(&lane_placements, window_b)?),
            window_a,
            display_frame,
            lane,
            drop_zone_size,
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("drag overlay hit no target".into()))?;
    interaction.present_drag_target(Some(DragSwapPlacement {
        target_rect: drag_target.target_rect,
        drop_zone: drag_target.drop_zone,
        drop_active: false,
    }));
    let overlay = interaction.drag_overlay_attributes();
    let target_frame_fill_alpha = interaction.drag_target_frame_fill_alpha();
    let inactive_alpha = interaction.drag_drop_zone_fill_alpha();
    if !overlay.is_visible
        || !overlay.ignores_mouse_events
        || overlay.level != 3
        || !rect_close(overlay.frame, drag_target.target_rect, 1.0)
        || target_frame_fill_alpha.is_none_or(|alpha| alpha > 0.001)
        || interaction
            .drag_drop_zone_frame()
            .is_none_or(|drop_zone| !rect_close(drop_zone, drag_target.drop_zone, 1.0))
        || inactive_alpha
            .is_none_or(|alpha| (alpha - interaction_spec.swap_drop_zone_fill_alpha).abs() > 0.001)
    {
        return Err(ProbeFailure::Failed(format!(
            "drag target overlay attributes mismatch: {overlay:?}; target={drag_target:?}; drop_zone={:?}; target_frame_fill_alpha={target_frame_fill_alpha:?}; inactive_alpha={inactive_alpha:?}",
            interaction.drag_drop_zone_frame(),
        )));
    }
    interaction.present_drag_target(Some(DragSwapPlacement {
        drop_active: true,
        ..DragSwapPlacement {
            target_rect: drag_target.target_rect,
            drop_zone: drag_target.drop_zone,
            drop_active: false,
        }
    }));
    let active_alpha = interaction.drag_drop_zone_fill_alpha();
    if active_alpha.is_none_or(|alpha| {
        (alpha - interaction_spec.swap_drop_zone_active_fill_alpha).abs() > 0.001
            || inactive_alpha.is_some_and(|inactive| alpha <= inactive)
    }) {
        return Err(ProbeFailure::Failed(format!(
            "drag target active fill did not brighten: inactive={inactive_alpha:?} active={active_alpha:?}"
        )));
    }
    probe_log!(
        "drag_target_overlay=pass full_target_frame:true transparent_target_frame:true target:{:?} fixed_drop_zone:{:?} inactive_fill:{inactive_alpha:?} active_fill:{active_alpha:?}",
        drag_target.target_rect,
        drag_target.drop_zone
    );
    interaction.present_drag_target(None);
    if interaction.drag_overlay_attributes().is_visible {
        return Err(ProbeFailure::Failed(
            "drag target overlay remained visible after dismissal".into(),
        ));
    }
    probe_log!(
        "drag_overlay=visible level:3 ignores_mouse_events:true frame:{:.0}x{:.0} dismissed:true",
        overlay.frame.size.width,
        overlay.frame.size.height
    );

    // An unmodified drag over WindowServer-visible helper windows completes a swap.
    let before_drag_events = pointer_events.lock().expect("pointer event lock").len();
    let drop_point = center(projected_rect(&lane_placements, window_b)?);
    let swap_poster =
        post_mouse_sequence_async(source_point, drop_point, drop_point, CGEventFlags::empty());
    wait_for_pointer_event(pointer_events, before_drag_events, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Global,
                ..
            }
        )
    })?;
    wait_for_pointer_event(pointer_events, before_drag_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = swap_poster.join();
    let down_point = pointer_events
        .lock()
        .expect("pointer event lock")
        .get(before_drag_events..)
        .unwrap_or_default()
        .iter()
        .find_map(|event| match event {
            PointerEvent::MouseDown { point, .. } => Some(*point),
            _ => None,
        })
        .ok_or_else(|| ProbeFailure::Failed("real drag mouse down was not captured".into()))?;
    let mut gesture = DragGesture::begin(DragSource::Real, Some(window_a), down_point);
    gesture.update_pointer(drop_point);
    gesture.note_window_moved(window_a);
    if !gesture.is_armed() {
        return Err(ProbeFailure::Failed(
            "real drag did not arm from pointer and window movement".into(),
        ));
    }
    let drop = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("real drop pointer: {error}")))?;
    let target = {
        let view = engine.current_space_view().ok_or_else(|| {
            ProbeFailure::Failed("the probe engine lost its current Known Space".into())
        })?;
        drag_target_at(
            view.tree(),
            view.layout_memory(),
            drop,
            window_a,
            display_frame,
            lane,
            drop_zone_size,
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("real drag drop hit no container".into()))?;
    if target.window_id != window_b
        || !target.drop_zone.contains(drop)
        || !engine.swap_windows(window_a, target.window_id)
    {
        return Err(ProbeFailure::Failed(
            "real drag success did not swap the expected tree slots".into(),
        ));
    }
    let swapped_order = projected_tree(&engine)?.all_window_ids();
    if swapped_order.first() != Some(&window_b) || swapped_order.get(1) != Some(&window_a) {
        return Err(ProbeFailure::Failed(format!(
            "real drag swap order mismatch: {swapped_order:?}"
        )));
    }
    probe_log!(
        "drag_drop=success source:{} target:{} modifiers:none drop_zone:true order:{swapped_order:?}",
        window_a.0,
        window_b.0
    );

    let before_miss = projected_tree(&engine)?.all_window_ids();
    let miss_target_rect = projected_rect(&lane_placements, window_b)?;
    let miss_point = Point::new(
        miss_target_rect.origin.x + 2.0,
        miss_target_rect.origin.y + 2.0,
    );
    let before_miss_events = pointer_events.lock().expect("pointer event lock").len();
    let miss_poster = post_mouse_sequence_async(
        center(projected_rect(&lane_placements, window_a)?),
        miss_point,
        miss_point,
        CGEventFlags::empty(),
    );
    wait_for_pointer_event(pointer_events, before_miss_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = miss_poster.join();
    let miss_pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("missed drop pointer: {error}")))?;
    let (miss_target, outside_target) = {
        let view = engine.current_space_view().ok_or_else(|| {
            ProbeFailure::Failed("the probe engine lost its current Known Space".into())
        })?;
        (
            drag_target_at(
                view.tree(),
                view.layout_memory(),
                miss_pointer,
                window_a,
                display_frame,
                lane,
                drop_zone_size,
            ),
            drag_target_at(
                view.tree(),
                view.layout_memory(),
                Point::new(lane.origin.x + 5.0, lane.origin.y + 5.0),
                window_a,
                display_frame,
                lane,
                drop_zone_size,
            ),
        )
    };
    if miss_target.is_none_or(|target| target.drop_zone.contains(miss_pointer))
        || outside_target.is_some()
        || projected_tree(&engine)?.all_window_ids() != before_miss
    {
        return Err(ProbeFailure::Failed(
            "real drag miss unexpectedly armed a Drop Zone or changed the tree".into(),
        ));
    }
    probe_log!(
        "drag_drop=miss target_frame:true drop_zone:false outside_target:false tree_unchanged:true"
    );
    interaction.present_drag_target(None);
    interaction.update_split_handles(&[]);
    probe_real_daemon_interactions(desktop, &window_ids[..3], pointer_events, root, true)?;
    probe_standin_proxy_drop_zone(desktop, &window_ids[..3], display_frame, lane)?;
    Ok(())
}

fn probe_standin_proxy_drop_zone(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    display_frame: Rect,
    lane: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy probe needs three fixture windows, got {window_ids:?}"
        )));
    }
    let lane = Rect::new(
        lane.origin.x,
        lane.origin.y,
        lane.size.width.min(1_000.0),
        lane.size.height,
    );
    let source_window = window_ids[0];
    let target_window = window_ids[1];
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 20.0,
            bottom: 20.0,
            left: 20.0,
            right: 20.0,
        },
        gap: 16.0,
        min_container_size: spool_domain::Size::new(100.0, 100.0),
        ..LayoutConfig::default()
    };
    // The probe lays the fixture out through the production layout pass of the
    // current Known Space, so the cached interaction rects, the stand-in proxies
    // and the swap all belong to a Tree the engine owns. The equal three-child
    // shape keeps all three containers the same size, so one layout rule selects
    // the same stand-in state for each; the dwindled split this replaced gave the
    // lower pair 272pt of height, below the 550pt minimum height of the third
    // helper window, and the layout pass recorded a refused write.
    let mut engine = probe_engine(config);
    let leaves = window_ids[..3]
        .iter()
        .enumerate()
        .map(|(index, window_id)| ContainerNode::leaf(NodeId(31 + index as u64), *window_id))
        .collect();
    engine.set_tree_root(Some(ContainerNode::split(
        NodeId(34),
        SplitOrientation::Horizontal,
        leaves,
        Some(vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
    )));

    let writer = SystemWindowWriter::new();
    let diagnostics = ProbeDiagnostics::default();
    let presentation = StandInPresentationSpec::default();
    let mut standins = SystemStandInPresenter::new(SystemDesktop::new(), presentation)
        .map_err(ProbeFailure::Failed)?;
    let initial = engine.apply_layout(lane, desktop, &writer, &diagnostics, &mut standins);
    if initial.errors != 0 {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy layout reported errors: {initial:?}"
        )));
    }

    let (proxy_rect, source_rect, target_node) = {
        let view = engine.current_space_view().ok_or_else(|| {
            ProbeFailure::Failed("the stand-in probe lost its Known Space".into())
        })?;
        let target_node = view
            .tree()
            .find_leaf(target_window)
            .map(|(node_id, _)| node_id);
        let source_node = view
            .tree()
            .find_leaf(source_window)
            .map(|(node_id, _)| node_id);
        (
            view.layout_memory().interaction_rect(target_window),
            view.layout_memory()
                .interaction_rect(source_window)
                .or_else(|| source_node.and_then(|node_id| initial.layouts.get(&node_id).copied())),
            target_node,
        )
    };
    let proxy_rect = proxy_rect.ok_or_else(|| {
        ProbeFailure::Failed("the stand-in target had no cached interaction rect".into())
    })?;
    let target_node = target_node.ok_or_else(|| {
        ProbeFailure::Failed("the stand-in target was not a container in the current Tree".into())
    })?;
    let actual_proxy_rect = standins.window_frame(target_window).ok_or_else(|| {
        ProbeFailure::Failed("the real AppKit stand-in frame was unavailable".into())
    })?;
    if !rect_close(actual_proxy_rect, proxy_rect, 1.0) {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy geometry mismatch: cached={proxy_rect:?} actual={actual_proxy_rect:?} presented={}",
            standins.presented_count()
        )));
    }

    let source_rect = source_rect.ok_or_else(|| {
        ProbeFailure::Failed("stand-in source interaction rect unavailable".into())
    })?;
    let down = center(source_rect);
    let mut gesture = DragGesture::begin(DragSource::StandIn, Some(source_window), down);
    gesture.update_pointer(Point::new(down.x + 7.9, down.y));
    if gesture.is_armed() {
        return Err(ProbeFailure::Failed(
            "stand-in armed below the 8pt pointer threshold".into(),
        ));
    }
    gesture.update_pointer(Point::new(down.x + 8.0, down.y));
    if gesture.is_armed() {
        return Err(ProbeFailure::Failed(
            "stand-in armed at exactly 8pt without AXWindowMoved".into(),
        ));
    }
    gesture.update_pointer(Point::new(down.x + 8.1, down.y));
    if !gesture.is_armed() {
        return Err(ProbeFailure::Failed(
            "stand-in did not arm beyond 8pt without AXWindowMoved".into(),
        ));
    }

    engine.update_layout_config(|config| config.padding.left += 48.0);
    let current_container = projected_tree(&engine)?
        .compute_layout(lane)
        .get(&target_node)
        .copied()
        .ok_or_else(|| {
            ProbeFailure::Failed("the stand-in target has no container in the new layout".into())
        })?;
    if rect_close(current_container, proxy_rect, 0.1) {
        return Err(ProbeFailure::Failed(
            "proxy probe did not make the cached rect differ from the current container".into(),
        ));
    }

    let spec = spool_domain::InteractionPresentationSpec::default();
    let drop_zone_size = Size::new(spec.swap_drop_zone_width, spec.swap_drop_zone_height);
    let drop = center(proxy_rect);
    let target = {
        let view = engine.current_space_view().ok_or_else(|| {
            ProbeFailure::Failed("the stand-in probe lost its Known Space".into())
        })?;
        drag_target_at(
            view.tree(),
            view.layout_memory(),
            drop,
            source_window,
            display_frame,
            lane,
            drop_zone_size,
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("cached stand-in proxy hit no target".into()))?;
    let expected_drop_zone = spool_domain::centered_drop_zone(proxy_rect, drop_zone_size);
    if target.window_id != target_window
        || !rect_close(target.target_rect, proxy_rect, 0.1)
        || !rect_close(target.drop_zone, expected_drop_zone, 0.1)
        || !target.drop_zone.contains(drop)
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy target mismatch: target={target:?} proxy={proxy_rect:?} expected_drop_zone={expected_drop_zone:?}"
        )));
    }
    if !engine.swap_windows(source_window, target.window_id) {
        return Err(ProbeFailure::Failed(
            "stand-in proxy drop did not swap the two leaf slots".into(),
        ));
    }
    let swapped_order = projected_tree(&engine)?.all_window_ids();
    if swapped_order.first() != Some(&target_window)
        || swapped_order.get(1) != Some(&source_window)
        || swapped_order.get(2) != Some(&window_ids[2])
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy swap changed the wrong slots: {swapped_order:?}"
        )));
    }
    let swapped = engine.apply_layout(lane, desktop, &writer, &diagnostics, &mut standins);
    if swapped.errors != 0 {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy swap layout reported errors: {swapped:?}"
        )));
    }
    pump_main_loop(Duration::from_millis(100));
    for window_id in &window_ids[..3] {
        standins.dismiss(*window_id);
    }
    if standins.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "stand-in proxy probe left AppKit stand-ins behind".into(),
        ));
    }
    probe_log!(
        "standin_proxy=pass proxy:{:.0}x{:.0} fixed_drop_zone:{:.0}x{:.0} arm_threshold:>8 ax_window_moved_required:false swapped:{swapped_order:?}",
        proxy_rect.size.width,
        proxy_rect.size.height,
        spec.swap_drop_zone_width,
        spec.swap_drop_zone_height
    );
    Ok(())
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

fn probe_real_daemon_interactions(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
    root: &Path,
    include_drag_swap: bool,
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

    if !include_drag_swap {
        stop_probe_daemon(&socket, &mut child);
        return Ok(());
    }

    pump_main_loop(Duration::from_millis(750));
    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
    let drag_before = send_probe_rpc(
        &socket,
        r#"{"id":"drag-swap-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let drag_before_windows = tree_window_ids(&drag_before);
    if drag_before_windows.len() != 3 {
        return Err(ProbeFailure::Failed(format!(
            "drag swap fixture expected three leaves: {drag_before_windows:?}; tree={drag_before}"
        )));
    }
    let drag_source = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("drag source read: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("drag source unavailable".into()))?;
    let source_rect = drag_source
        .frame
        .ok_or_else(|| ProbeFailure::Failed("drag source frame unavailable".into()))?;
    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(drag_source.window.pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        pump_main_loop(Duration::from_millis(150));
    }
    let target_rect = desktop
        .live_window(drag_before_windows[1])
        .map_err(|error| ProbeFailure::Failed(format!("drag target read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("drag target frame unavailable".into()))?;
    let before_drag_events = pointer_events.lock().expect("pointer event lock").len();
    let drag_started = Instant::now();
    let (poster, dragged, release) = post_mouse_drag_hold_async(
        titlebar_point(source_rect),
        center(target_rect),
        center(target_rect),
        CGEventFlags::empty(),
    );
    if let Err(error) = dragged.recv_timeout(Duration::from_secs(3)) {
        let _ = release.send(());
        let _ = poster.join();
        return Err(ProbeFailure::Failed(format!(
            "real drag did not reach the target while the mouse was held: {error}"
        )));
    }
    let overlay_result = wait_for_daemon_overlay(desktop, daemon_pid, target_rect);
    let _ = release.send(());
    let up_posted = poster.join().unwrap_or(drag_started);
    let overlay_id = overlay_result?;
    probe_log!(
        "real_daemon_drag_overlay=pass target:{} bounds:{target_rect:?} overlay_window:{} full_target_rect:true drop_zone_geometry_and_active_fill:appkit-contract",
        drag_before_windows[1].0,
        overlay_id.0
    );
    let drag_deadline = up_posted + Duration::from_secs(3);
    let mut drag_after = String::new();
    let mut drag_after_windows = drag_before_windows.clone();
    while Instant::now() < drag_deadline {
        pump_main_loop(Duration::from_millis(25));
        drag_after = send_probe_rpc(
            &socket,
            r#"{"id":"drag-swap-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        drag_after_windows = tree_window_ids(&drag_after);
        if drag_after_windows != drag_before_windows {
            break;
        }
    }
    let drag_latency = up_posted.elapsed();
    let drag_source_after = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("drag source reread: {error}")))?
        .and_then(|window| window.frame);
    if drag_after_windows == drag_before_windows {
        let drag_pointer = desktop
            .pointer_location()
            .map_err(|error| ProbeFailure::Failed(format!("drag pointer reread: {error}")))?;
        let drag_events = pointer_events
            .lock()
            .expect("pointer event lock")
            .get(before_drag_events..)
            .unwrap_or_default()
            .to_vec();
        let interaction_spec = spool_domain::InteractionPresentationSpec::default();
        let target_drop_zone = spool_domain::centered_drop_zone(
            target_rect,
            Size::new(
                interaction_spec.swap_drop_zone_width,
                interaction_spec.swap_drop_zone_height,
            ),
        );
        return Err(ProbeFailure::Failed(format!(
            "real native drag did not swap windows: before={drag_before_windows:?}; source_before={source_rect:?}; source_after={drag_source_after:?}; target={target_rect:?}; drop_zone={target_drop_zone:?}; pointer={drag_pointer:?}; pointer_events={drag_events:?}; tree={drag_after}"
        )));
    }
    if drag_source_after.is_none_or(|after| rect_close(after, source_rect, 1.0)) {
        return Err(ProbeFailure::Failed(format!(
            "real titlebar drag did not move the source window: source_before={source_rect:?} source_after={drag_source_after:?}; pointer_events={:?}",
            pointer_events
                .lock()
                .expect("pointer event lock")
                .get(before_drag_events..)
                .unwrap_or_default()
        )));
    }
    if drag_latency > Duration::from_millis(300) {
        let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "real native drag swap was delayed: latency={drag_latency:?}; before={drag_before_windows:?} after={drag_after_windows:?}; daemon_log={daemon_log}"
        )));
    }
    let expected_drag_windows = vec![
        drag_before_windows[1],
        drag_before_windows[0],
        drag_before_windows[2],
    ];
    if drag_after_windows != expected_drag_windows {
        return Err(ProbeFailure::Failed(format!(
            "real native drag changed container structure instead of two leaf slots: before={drag_before_windows:?} after={drag_after_windows:?} expected={expected_drag_windows:?}"
        )));
    }
    probe_log!(
        "real_daemon_drag_swap=pass modifiers:none latency:{drag_latency:?} source:{source_rect:?}->{drag_source_after:?} leaf_order:{drag_before_windows:?}->{drag_after_windows:?}"
    );

    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
    let reverse_source_rect = desktop
        .live_window(drag_before_windows[1])
        .map_err(|error| ProbeFailure::Failed(format!("reverse drag source read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("reverse drag source frame unavailable".into()))?;
    let reverse_target_rect = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("reverse drag target read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("reverse drag target frame unavailable".into()))?;
    let restore_started = Instant::now();
    let restore_poster = post_mouse_sequence_async(
        titlebar_point(reverse_source_rect),
        center(reverse_target_rect),
        center(reverse_target_rect),
        CGEventFlags::empty(),
    );
    let restore_up_posted = restore_poster.join().unwrap_or(restore_started);
    let restore_deadline = restore_up_posted + Duration::from_secs(3);
    let mut restored_drag_tree = String::new();
    let mut restored_drag_windows = drag_after_windows.clone();
    while Instant::now() < restore_deadline {
        pump_main_loop(Duration::from_millis(25));
        restored_drag_tree = send_probe_rpc(
            &socket,
            r#"{"id":"drag-swap-restored-tree","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        restored_drag_windows = tree_window_ids(&restored_drag_tree);
        if restored_drag_windows == drag_before_windows {
            break;
        }
    }
    let restore_latency = restore_up_posted.elapsed();
    if restored_drag_windows != drag_before_windows {
        return Err(ProbeFailure::Failed(format!(
            "reverse native drag did not restore leaf order: expected={drag_before_windows:?} actual={restored_drag_windows:?}; tree={restored_drag_tree}"
        )));
    }
    if restore_latency > Duration::from_millis(300) {
        let daemon_log = fs::read_to_string(probe_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "reverse native drag swap was delayed: latency={restore_latency:?}; daemon_log={daemon_log}"
        )));
    }
    probe_log!(
        "real_daemon_drag_swap=pass direction:reverse modifiers:none latency:{restore_latency:?} leaf_order:{drag_after_windows:?}->{restored_drag_windows:?}"
    );

    let content_tree_before = send_probe_rpc(
        &socket,
        r#"{"id":"content-drag-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let content_windows_before = tree_window_ids(&content_tree_before);
    let content_source_frame = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("content drag source read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("content drag source frame unavailable".into()))?;
    let content_target_frame = desktop
        .live_window(drag_before_windows[1])
        .map_err(|error| ProbeFailure::Failed(format!("content drag target read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("content drag target frame unavailable".into()))?;
    let (content_poster, content_dragged, content_release) = post_mouse_drag_hold_async(
        center(content_source_frame),
        center(content_target_frame),
        center(content_target_frame),
        CGEventFlags::empty(),
    );
    if let Err(error) = content_dragged.recv_timeout(Duration::from_secs(3)) {
        let _ = content_release.send(());
        let _ = content_poster.join();
        return Err(ProbeFailure::Failed(format!(
            "content drag did not reach the target while the mouse was held: {error}"
        )));
    }
    let no_overlay_result = assert_no_daemon_overlay(desktop, daemon_pid, content_target_frame);
    if let Err(error) = content_release.send(()) {
        let _ = content_poster.join();
        return Err(ProbeFailure::Failed(format!(
            "content drag release channel closed: {error}"
        )));
    }
    let _ = content_poster.join();
    no_overlay_result?;
    pump_main_loop(Duration::from_millis(750));
    let content_tree_after = send_probe_rpc(
        &socket,
        r#"{"id":"content-drag-after","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let content_source_after = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("content drag source reread: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("content drag source frame disappeared".into()))?;
    if tree_window_ids(&content_tree_after) != content_windows_before
        || !rect_close(content_source_after, content_source_frame, 1.0)
    {
        return Err(ProbeFailure::Failed(format!(
            "content drag changed the tree or moved the source window: before={content_windows_before:?} after={:?} frame_before={content_source_frame:?} frame_after={content_source_after:?}",
            tree_window_ids(&content_tree_after)
        )));
    }
    probe_log!(
        "real_daemon_content_drag=pass modifiers:none tree_unchanged:true window_unmoved:true"
    );

    wait_for_daemon_responsive(&socket, Duration::from_secs(5))?;
    let miss_tree_before = send_probe_rpc(
        &socket,
        r#"{"id":"drop-zone-miss-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let miss_windows_before = tree_window_ids(&miss_tree_before);
    let miss_source_frame = desktop
        .live_window(drag_before_windows[0])
        .map_err(|error| ProbeFailure::Failed(format!("drop-zone miss source read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("drop-zone miss source frame unavailable".into()))?;
    let miss_target_frame = desktop
        .live_window(drag_before_windows[1])
        .map_err(|error| ProbeFailure::Failed(format!("drop-zone miss target read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("drop-zone miss target frame unavailable".into()))?;
    let miss_drop = Point::new(
        miss_target_frame.origin.x + 2.0,
        miss_target_frame.origin.y + miss_target_frame.size.height / 2.0,
    );
    let miss_drop_zone_size = Size::new(
        spool_domain::InteractionPresentationSpec::default().swap_drop_zone_width,
        spool_domain::InteractionPresentationSpec::default().swap_drop_zone_height,
    );
    let miss_drop_zone = spool_domain::centered_drop_zone(miss_target_frame, miss_drop_zone_size);
    if !miss_target_frame.contains(miss_drop) || miss_drop_zone.contains(miss_drop) {
        return Err(ProbeFailure::Failed(format!(
            "outside-Zone miss point was not inside the target and outside its fixed Drop Zone: target={miss_target_frame:?} zone={miss_drop_zone:?} pointer={miss_drop:?}"
        )));
    }
    let miss_poster = post_mouse_sequence_async(
        titlebar_point(miss_source_frame),
        miss_drop,
        miss_drop,
        CGEventFlags::empty(),
    );
    let miss_up_posted = miss_poster.join().unwrap_or_else(|_| Instant::now());
    let miss_deadline = miss_up_posted + Duration::from_secs(3);
    let mut miss_tree_after = String::new();
    let mut miss_source_after = miss_source_frame;
    while Instant::now() < miss_deadline {
        pump_main_loop(Duration::from_millis(25));
        miss_tree_after = send_probe_rpc(
            &socket,
            r#"{"id":"drop-zone-miss-after","method":"tree"}"#,
            Duration::from_secs(5),
        )?;
        miss_source_after = desktop
            .live_window(drag_before_windows[0])
            .map_err(|error| ProbeFailure::Failed(format!("drop-zone miss reread: {error}")))?
            .and_then(|window| window.frame)
            .unwrap_or(miss_source_after);
        if tree_window_ids(&miss_tree_after) == miss_windows_before
            && rect_close(miss_source_after, miss_source_frame, 1.0)
        {
            break;
        }
    }
    if tree_window_ids(&miss_tree_after) != miss_windows_before
        || !rect_close(miss_source_after, miss_source_frame, 1.0)
    {
        return Err(ProbeFailure::Failed(format!(
            "outside-Drop-Zone release did not reconcile without swapping: before={miss_windows_before:?} after={:?} source_before={miss_source_frame:?} source_after={miss_source_after:?} tree={miss_tree_after}",
            tree_window_ids(&miss_tree_after)
        )));
    }
    probe_log!(
        "real_daemon_drag_miss=pass modifiers:none tree_unchanged:true source_reconciled:true"
    );

    let before_swap = send_probe_rpc(
        &socket,
        r#"{"id":"window-swap-before","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let before_windows = tree_window_ids(&before_swap);
    let focused = tree_focused_window_id(&before_swap);
    if before_windows.len() != 3 || focused != before_windows.first().copied() {
        return Err(ProbeFailure::Failed(format!(
            "window-swap fixture expected three windows with the first leaf focused, got windows={before_windows:?} focused={focused:?}; tree={before_swap}"
        )));
    }
    let swap_response = send_probe_rpc(
        &socket,
        r#"{"id":"window-swap-apply","method":"swap","params":{"direction":"right","scope":"window"}}"#,
        Duration::from_secs(5),
    )?;
    if !swap_response.contains(r#""status":"swapped""#) {
        return Err(ProbeFailure::Failed(format!(
            "swapWindow RPC did not report swapped: {swap_response}"
        )));
    }
    let after_swap = send_probe_rpc(
        &socket,
        r#"{"id":"window-swap-after","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    let after_windows = tree_window_ids(&after_swap);
    let before_tree = current_tree(&before_swap).ok_or_else(|| {
        ProbeFailure::Failed(format!("swapWindow before tree unavailable: {before_swap}"))
    })?;
    let after_tree = current_tree(&after_swap).ok_or_else(|| {
        ProbeFailure::Failed(format!("swapWindow after tree unavailable: {after_swap}"))
    })?;
    let mut sorted_before = before_windows.clone();
    let mut sorted_after = after_windows.clone();
    sorted_before.sort();
    sorted_after.sort();
    let changed_slots = before_windows
        .iter()
        .zip(&after_windows)
        .filter(|(before, after)| before != after)
        .count();
    if sorted_after != sorted_before
        || changed_slots != 2
        || tree_structure_shape(&after_tree) != tree_structure_shape(&before_tree)
    {
        return Err(ProbeFailure::Failed(format!(
            "swapWindow did not exchange exactly two leaf windows while preserving container structure: before={before_windows:?} after={after_windows:?} changed_slots={changed_slots}; before_tree={before_tree}; after_tree={after_tree}"
        )));
    }
    let restore_response = send_probe_rpc(
        &socket,
        r#"{"id":"window-swap-restore","method":"swap","params":{"direction":"left","scope":"window"}}"#,
        Duration::from_secs(5),
    )?;
    if !restore_response.contains(r#""status":"swapped""#) {
        return Err(ProbeFailure::Failed(format!(
            "swapWindow restore did not report swapped: {restore_response}"
        )));
    }
    let restored = send_probe_rpc(
        &socket,
        r#"{"id":"window-swap-restored-tree","method":"tree"}"#,
        Duration::from_secs(5),
    )?;
    if tree_window_ids(&restored) != before_windows {
        return Err(ProbeFailure::Failed(format!(
            "swapWindow restore did not recover the original leaf order: before={before_windows:?} restored={:?}; tree={restored}",
            tree_window_ids(&restored)
        )));
    }
    probe_log!(
        "real_daemon_swap_window=pass direction:right leaf_order:{before_windows:?}->{after_windows:?} restored:true"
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

fn tree_structure_shape(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(fields) => {
            let mut shape = serde_json::Map::new();
            for (key, value) in fields {
                if key != "windowId" && key != "focused" && key != "containerId" {
                    shape.insert(key.clone(), tree_structure_shape(value));
                }
            }
            serde_json::Value::Object(shape)
        }
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.iter().map(tree_structure_shape).collect())
        }
        value => value.clone(),
    }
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

fn tree_focused_window_id(response: &str) -> Option<WindowId> {
    fn visit(value: &serde_json::Value) -> Option<WindowId> {
        match value {
            serde_json::Value::Object(fields) => {
                if fields.get("focused").and_then(serde_json::Value::as_bool) == Some(true)
                    && let Some(window_id) = fields
                        .get("windowId")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|value| value.parse::<u32>().ok())
                {
                    return Some(WindowId(window_id));
                }
                fields.values().find_map(visit)
            }
            serde_json::Value::Array(values) => values.iter().find_map(visit),
            _ => None,
        }
    }
    current_tree(response).as_ref().and_then(visit)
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

fn wait_for_daemon_overlay(
    desktop: &SystemDesktop,
    daemon_pid: ProcessId,
    expected: Rect,
) -> Result<WindowId, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        pump_main_loop(Duration::from_millis(25));
        if let Some(window_id) = daemon_overlays_at(desktop, daemon_pid, expected)?
            .into_iter()
            .next()
        {
            return Ok(window_id);
        }
    }
    let daemon_windows = desktop
        .windows(WindowFilterOptions::all(), None)
        .map_err(|error| ProbeFailure::Failed(format!("read daemon windows: {error}")))?
        .into_iter()
        .filter(|window| window.pid == daemon_pid)
        .map(|window| (window.id, window.layer, window.cg_bounds))
        .collect::<Vec<_>>();
    Err(ProbeFailure::Failed(format!(
        "real drag never exposed a daemon overlay matching the target rect: target={expected:?}; daemon_windows={daemon_windows:?}"
    )))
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
