use super::*;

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

pub(super) fn probe_drag_swap_and_overlays(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    display_frame: Rect,
    screen: Rect,
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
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
    let mut tree = ContainerTree::new(config);
    let leaf_a = ContainerNode::leaf(NodeId(21), window_a);
    let leaf_b = ContainerNode::leaf(NodeId(22), window_b);
    let leaf_c = ContainerNode::leaf(NodeId(23), window_c);
    let root = ContainerNode::split(
        NodeId(24),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), leaf_b.clone(), leaf_c.clone()],
        Some(vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
    );
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_a.id()));

    let writer = SystemWindowWriter::new();
    let layouts = tree.compute_layout(lane);
    for (window_id, node_id) in [
        (window_a, leaf_a.id()),
        (window_b, leaf_b.id()),
        (window_c, leaf_c.id()),
    ] {
        writer
            .place(window_id, layouts[&node_id], false)
            .map_err(|error| ProbeFailure::Failed(format!("place drag helper: {error}")))?;
    }
    pump_main_loop(Duration::from_millis(250));

    let source_rect = layouts[&leaf_a.id()];
    let source_point = center(source_rect);
    let mut standin =
        SystemStandInPresenter::new(SystemDesktop::new(), StandInPresentationSpec::default())
            .map_err(ProbeFailure::Failed)?;
    standin.present(window_a, source_rect, StandInContent::IconOnly);
    pump_main_loop(Duration::from_millis(100));
    let layer_order = desktop
        .window_ids_at(source_point)
        .map_err(|error| ProbeFailure::Failed(format!("drag target layer order: {error}")))?;
    let picked = tiled_window_in_layer_order(&layer_order, &tree).ok_or_else(|| {
        ProbeFailure::Failed("real layer order contained no current tree member".into())
    })?;
    if picked != window_a {
        return Err(ProbeFailure::Failed(format!(
            "drag target picked #{}, expected #{}; layer order={layer_order:?}",
            picked.0, window_a.0
        )));
    }
    probe_log!(
        "drag_target=layer_order tree_window:{} ignored_unrelated:{} spool_standin_present:true",
        picked.0,
        unrelated.0
    );
    standin.dismiss(window_a);
    standin.dismiss(window_a);
    if standin.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "drag probe stand-in did not dismiss exactly once".into(),
        ));
    }

    let mut interaction =
        SystemInteraction::new(spool_domain::InteractionPresentationSpec::default())
            .map_err(ProbeFailure::Failed)?;
    let placements = split_handle_placements(&tree, lane);
    if placements.len() < 2 {
        return Err(ProbeFailure::Failed(format!(
            "three-child split should expose two handles, got {}",
            placements.len()
        )));
    }
    interaction.update_split_handles(&placements);
    let handle_attributes = interaction.split_handle_attributes();
    if handle_attributes.len() != placements.len()
        || handle_attributes.iter().any(|attributes| {
            !attributes.is_visible
                || attributes.ignores_mouse_events
                || attributes.level != 3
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
    let before_ratio = tree.root().unwrap().ratios()[0];
    tree.adjust_ratio(
        ratio_change.split_id,
        ratio_change.left_child_index,
        ratio_change.delta,
        tree.config.min_container_size,
        ratio_change.parent_rect,
    );
    let after_ratio = tree.root().unwrap().ratios()[0];
    if !after_ratio.is_finite() || after_ratio <= before_ratio || !handle_drag.end() {
        return Err(ProbeFailure::Failed(format!(
            "split ratio did not follow the real drag: {before_ratio} -> {after_ratio}"
        )));
    }
    probe_log!(
        "split_handle_drag=mouse_events ratio:{before_ratio:.3}->{after_ratio:.3} cursor:horizontal_resize"
    );

    interaction.update_split_handles(&placements);
    let drag_target = layouts[&leaf_b.id()];
    interaction.present_drag_target(Some(drag_target));
    let overlay = interaction.drag_overlay_attributes();
    if !overlay.is_visible
        || !overlay.ignores_mouse_events
        || overlay.level != 3
        || !rect_close(overlay.frame, drag_target, 1.0)
    {
        return Err(ProbeFailure::Failed(format!(
            "drag target overlay attributes mismatch: {overlay:?}"
        )));
    }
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

    // A real Option-only drag over WindowServer-visible helper windows completes a swap.
    let before_drag_events = pointer_events.lock().expect("pointer event lock").len();
    let drop_point = center(layouts[&leaf_b.id()]);
    let swap_poster = post_mouse_sequence_async(
        source_point,
        drop_point,
        drop_point,
        CGEventFlags::MaskAlternate,
    );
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
    let down_modifiers = pointer_events
        .lock()
        .expect("pointer event lock")
        .get(before_drag_events..)
        .unwrap_or_default()
        .iter()
        .find_map(|event| match event {
            PointerEvent::MouseDown { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .ok_or_else(|| ProbeFailure::Failed("real drag mouse down was not captured".into()))?;
    let gesture = DragGesture::begin(DragSource::Real, Some(window_a), down_modifiers);
    if !gesture.is_armed() {
        return Err(ProbeFailure::Failed(format!(
            "real drag did not latch Option at mouse down: {down_modifiers}"
        )));
    }
    let drop = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("real drop pointer: {error}")))?;
    let target = container_under(&tree, drop, window_a, display_frame, lane)
        .ok_or_else(|| ProbeFailure::Failed("real drag drop hit no container".into()))?;
    if target.window_id != window_b || !tree.swap_windows(window_a, target.window_id) {
        return Err(ProbeFailure::Failed(
            "real drag success did not swap the expected tree slots".into(),
        ));
    }
    let swapped_order = tree.all_window_ids();
    if swapped_order.first() != Some(&window_b) || swapped_order.get(1) != Some(&window_a) {
        return Err(ProbeFailure::Failed(format!(
            "real drag swap order mismatch: {swapped_order:?}"
        )));
    }
    probe_log!(
        "drag_drop=success source:{} target:{} modifiers:option order:{swapped_order:?}",
        window_a.0,
        window_b.0
    );

    let mut miss_tree = tree.clone();
    miss_tree.set_root(tree.root().cloned());
    let before_miss = miss_tree.all_window_ids();
    let miss_point = Point::new(lane.origin.x + 5.0, lane.origin.y + 5.0);
    let before_miss_events = pointer_events.lock().expect("pointer event lock").len();
    let miss_poster = post_mouse_sequence_async(
        center(layouts[&leaf_a.id()]),
        miss_point,
        miss_point,
        CGEventFlags::MaskAlternate,
    );
    wait_for_pointer_event(pointer_events, before_miss_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = miss_poster.join();
    let miss_pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("missed drop pointer: {error}")))?;
    if container_under(&miss_tree, miss_pointer, window_b, display_frame, lane).is_some()
        || miss_tree.all_window_ids() != before_miss
    {
        return Err(ProbeFailure::Failed(
            "real drag miss unexpectedly changed the tree".into(),
        ));
    }
    probe_log!("drag_drop=miss tree_unchanged:true");
    interaction.present_drag_target(None);
    interaction.update_split_handles(&[]);
    Ok(())
}

pub(super) fn center(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

fn rect_close(actual: Rect, expected: Rect, tolerance: f64) -> bool {
    (actual.origin.x - expected.origin.x).abs() <= tolerance
        && (actual.origin.y - expected.origin.y).abs() <= tolerance
        && (actual.size.width - expected.size.width).abs() <= tolerance
        && (actual.size.height - expected.size.height).abs() <= tolerance
}

fn post_mouse_sequence_async(
    down: Point,
    dragged: Point,
    up: Point,
    down_flags: CGEventFlags,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, down, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(80));
        post_mouse_event(CGEventType::LeftMouseDragged, dragged, down_flags)
            .expect("post asynchronous mouse drag");
        thread::sleep(Duration::from_millis(80));
        post_mouse_event(CGEventType::LeftMouseUp, up, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
    })
}
