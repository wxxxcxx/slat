use super::*;

#[test]
fn slot_drag_swaps_only_source_and_target_and_commits_once_interactively() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4), scripted_window(5)]);
    for window_id in [WindowId(3), WindowId(4), WindowId(5)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    let profile = current_view(&host.engine).slot_profile().clone();
    host.engine.add_floating_window(WindowId(5));
    let floating_before = (
        current_view(&host.engine).floating_layer().order().to_vec(),
        current_view(&host.engine)
            .floating_layer()
            .recency()
            .to_vec(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree_before = current_view(&host.engine).spine_tree();
    let layouts_before = tree_before.compute_layout(display.visible_frame);
    let leaf_nodes = tree_before.all_leaves();
    let source_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == WindowId(1)).then_some(*node))
        .unwrap();
    let target_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == WindowId(3)).then_some(*node))
        .unwrap();
    let source_rect = layouts_before[&source_node];
    let target_rect = layouts_before[&target_node];
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );

    world.borrow_mut().activated.clear();
    world.borrow_mut().raised.clear();
    interaction.events.borrow_mut().clear();
    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let reads_before = world.borrow().reads;
    let bounds_reads_before = world.borrow().bounds_reads;
    let live_reads_before = world.borrow().live_read_ids.len();
    let limits_reads_before = world.borrow().limits_reads;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let reads_after_snapshot = world.borrow().reads;
    let bounds_reads_after_snapshot = world.borrow().bounds_reads;
    assert_eq!(
        bounds_reads_after_snapshot,
        bounds_reads_before + 1,
        "MouseDown snapshots the current display's WindowServer bounds once"
    );
    assert_eq!(
        reads_after_snapshot, reads_before,
        "MouseDown does not need a fresh AX inventory"
    );
    let surfaces = world
        .borrow()
        .backdrop
        .last()
        .cloned()
        .flatten()
        .expect("MouseDown presents the source and candidate target surfaces");
    assert_eq!(
        surfaces
            .iter()
            .filter(|surface| surface.state == BackdropState::DragTarget)
            .count(),
        3
    );
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource
                && surface.key == BackdropSurfaceKey::Window(handle.source_window))
    );
    assert!(
        !surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragTargetActive)
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1), WindowId(4)],
        "only the source and target Slot contents exchange"
    );
    assert_eq!(view.slot_profile(), &profile);
    assert_eq!(view.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    assert_eq!(
        (
            view.floating_layer().order().to_vec(),
            view.floating_layer().recency().to_vec(),
        ),
        floating_before,
        "Slot Drag does not change Floating Layer stack or MRU order"
    );
    assert!(world.borrow().activated.is_empty());
    assert!(world.borrow().raised.is_empty());
    assert_eq!(world.borrow().writes, regular_writes_before);
    assert_eq!(
        world.borrow().interactive_writes - interactive_writes_before,
        2,
        "one interactive layout writes only the two swapped windows"
    );
    assert_eq!(world.borrow().reads, reads_after_snapshot);
    assert_eq!(
        world.borrow().bounds_reads,
        bounds_reads_after_snapshot,
        "the drag commit reads no more WindowServer bounds"
    );
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().limits_reads, limits_reads_before);

    let tree_after = view.spine_tree();
    assert_eq!(
        tree_after.compute_layout(display.visible_frame),
        layouts_before,
        "the swap changes content, not any Slot rectangle"
    );
    assert_eq!(
        tree_after
            .all_leaves()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<Vec<_>>(),
        leaf_nodes.iter().map(|(node, _)| *node).collect::<Vec<_>>(),
        "split direction and node identity remain in place"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], target_rect);
    assert_eq!(world.borrow().frames[&WindowId(3)], source_rect);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "successful Slot Drag must not enqueue a settled reconcile"
    );
    assert!(
        presented_drag_state_of(&world, BackdropState::DragTargetActive),
        "the hovered target is painted as the active one"
    );
    assert!(
        !last_backdrop_has_drag_state(&world),
        "MouseUp clears every Slot feedback surface"
    );

    for window_id in [WindowId(1), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive Layout Geometry Echoes are absorbed"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "unrelated geometry facts still dirty the scheduler"
    );
}

#[test]
fn slot_drag_does_not_arm_when_occlusion_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    world.borrow_mut().fail_windows = true;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "slot drag window inventory unreadable"
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("synthetic window enumeration"))
    }));
    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "the unreadable window inventory also defers the manual reconcile"
    );
}

#[test]
fn invalid_slot_drag_release_has_no_effect_and_reopens_the_gate() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let view = current_view(&host.engine);
    let chain_before = view.window_chain().window_ids();
    let profile_before = view.slot_profile().clone();
    let focus_before = view.focus_owner();
    let frames_before = world.borrow().frames.clone();
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let source_center = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: source_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: source_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(world.borrow().writes, regular_writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:Arrow")
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

#[test]
fn slot_drag_without_a_target_cancels_and_reopens_the_gate() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;

    // ADR-0043 §5: the ordinary hover cursor exists only while the handle is
    // revealed. Drive the reveal machine directly — a pointer move into the
    // visible difference, then one advance through the enter delay — instead
    // of through `on_tick`, whose session-window poll would re-adopt the
    // second live window into this test's single-window tree.
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let hover_at = Instant::now();
    host.slot_handle_presenter
        .adopt_region(vec![handle.handle_rect], true, hover_at);
    host.slot_handle_presenter
        .advance(hover_at + spool_domain::SLOT_DRAG_HANDLE_ENTER_DELAY);
    host.slot_handle_presenter.take_verdict_flip();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::DragSource);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:OpenHand"),
        "an invalid release over the revealed Handle restores its hover cursor"
    );
    assert!(!last_backdrop_has_drag_state(&world));
}

#[test]
fn a_screen_covering_source_keeps_its_drag_outline_surface() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );

    let handle = slot_drag_handle(&host);
    let center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource),
        "a covering window must keep its Floating drag outline: {surfaces:?}"
    );
}
