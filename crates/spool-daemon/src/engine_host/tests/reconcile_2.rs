use super::*;

/// The RM-RECON-001 probe asserts that one Manual Reconcile request adds
/// exactly one completed reconcile. A manual pass therefore re-reads through
/// the snapshot gate inside the same request instead of leaving the retry for
/// the engine loop to count as another reconcile.
#[test]
fn manual_reconcile_rereads_membership_inside_the_request() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.engine).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(WindowId(1)).unwrap().0;
        layouts[&node_id]
    };
    let ensures_before = world.borrow().snapshot_ensures;
    {
        let mut world = world.borrow_mut();
        // The first bounded wait still sees the invalidated generation; the
        // next one publishes before the read.
        world.fail_windows_until_ensure_count = ensures_before + 2;
    }

    let reconciles_before = host.completed_reconciles;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.completed_reconciles,
        reconciles_before + 1,
        "the retry stays inside the one manual request"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 2,
        "the manual request re-reads instead of trusting the invalidated generation"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the successful re-read applies the displaced window at its target frame"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a manual re-read that succeeds must not leave an automatic retry mark"
    );
}

/// A Manual Reconcile whose first pass reads every fact it needs must stop
/// there: the bounded re-read exists only for an unfinished pass, so a healthy
/// request pays for exactly one snapshot generation.
#[test]
fn manual_reconcile_that_finishes_first_time_reads_one_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before = world.borrow().snapshot_commits;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 1,
        "a completed first pass must not spend a second bounded snapshot wait"
    );
    assert_eq!(
        world.borrow().snapshot_commits,
        commits_before + 1,
        "the request releases the one generation it read"
    );
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a completed manual reconcile leaves no retry mark"
    );
}

#[test]
fn manual_reconcile_keeps_layout_facts_of_an_unrelated_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some()
    );

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some()
        );
    }

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![WindowId(3), WindowId(4)],
        "Manual Reconcile must leave members of an unrelated Known Space alone"
    );
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some(),
            "Manual Reconcile must not clear an unrelated Known Space's layout facts"
        );
    }
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some(),
        "the current Known Space keeps its own layout facts"
    );
}

#[test]
fn window_facts_only_mark_dirty_until_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let reads = world.borrow().reads;
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        world.borrow().reads,
        reads,
        "the event itself must not reconcile"
    );
    host.on_tick();
    assert!(
        world.borrow().reads > reads,
        "the next tick runs the sync pass"
    );
}

#[test]
fn the_settled_pass_after_a_fast_path_write_does_not_write_the_window_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    assert_eq!(writes_to_window(&world, window_id), 1);
    let writes_before_tick = world.borrow().writes;

    host.on_tick();

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the settled pass finds the window at the frame the fast path wrote"
    );
    // Neighbours still reflow: the single-window write does not pretend to
    // have moved the rest of the chain.
    assert!(
        world.borrow().writes > writes_before_tick,
        "the chain's other windows are written by the settled pass"
    );
}

#[test]
fn an_unreadable_appeared_window_defers_to_the_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_window_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a read failure never becomes a write attempt"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("appeared window fast path deferred")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the reconcile still owns the window"
    );

    world.borrow_mut().fail_live_window_for = None;
    host.on_tick();

    assert!(
        host.engine.contains_window_in_space(SpaceId(7), window_id),
        "the fallback reconcile still adopts the window"
    );
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the reconcile lands the same frame the fast path would have"
    );
}

#[test]
fn external_geometry_membership_and_system_events_each_mark_dirty() {
    let (mut host, _world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    for (fact, reason) in [
        (
            WindowFactChange::Moved(WindowId(1)),
            spool_domain::DirtyReason::WindowMoved,
        ),
        (
            WindowFactChange::Resized(WindowId(2)),
            spool_domain::DirtyReason::WindowResized,
        ),
        (
            WindowFactChange::Appeared(WindowId(3)),
            spool_domain::DirtyReason::WindowAppeared,
        ),
        (
            WindowFactChange::Vanished(WindowId(3)),
            spool_domain::DirtyReason::WindowVanished,
        ),
    ] {
        host.on_window_fact(fact);
        assert!(
            host.scheduler
                .take_for_tick()
                .is_some_and(|mark| mark.contains(reason))
        );
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| { mark.contains(spool_domain::DirtyReason::SpaceChanged) })
    );
}

#[test]
fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    let space_one_tree = current_view(&host.engine).spine_tree().clone();

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4)]
    );

    let root = current_view(&host.engine)
        .spine_tree()
        .root()
        .unwrap()
        .clone();
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(5), vec![SpaceId(8)]);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        current_view(&host.engine).spine_tree().root().unwrap().id(),
        root.id()
    );
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(5)]
    );

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(current_view(&host.engine).spine_tree(), space_one_tree);
}

#[test]
fn reconcile_evicts_a_window_that_floats_in_a_background_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    // The window belongs to both Spaces, so the background Space keeps it in
    // its own membership. What reconcile must drop is the stale Floating Layer
    // entry: the window is showing in the current Space, not there.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7), SpaceId(8)]);
    host.start();
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1)]
    );

    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(1))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| layer.contains(WindowId(1)))
    );

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| !layer.contains(WindowId(1))),
        "a window reconciled into the current Known Space must not stay floating in a background one"
    );
    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), WindowId(1)),
        "the current Known Space keeps the window"
    );
}

#[test]
fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_a = spool_domain::ContainerNode::leaf(spool_domain::NodeId(101), WindowId(1));
    let leaf_b = spool_domain::ContainerNode::leaf(spool_domain::NodeId(102), WindowId(2));
    let root = spool_domain::ContainerNode::Split {
        id: spool_domain::NodeId(103),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.35, 0.65],
    };
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().tiled(root.clone()),
    );
    let imported_tree = current_view(&host.engine).spine_tree();
    let imported_leaf = imported_tree.find_leaf(WindowId(1)).unwrap().0;
    let initial_expected =
        imported_tree.compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&imported_leaf];
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            initial_expected.origin.x + 80.0,
            initial_expected.origin.y,
            initial_expected.size.width,
            initial_expected.size.height,
        ),
    );
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    let profile = current_view(&host.engine).slot_profile();
    assert!((profile.ratio(0) - 0.35).abs() < 1e-12);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .find_leaf(WindowId(3))
            .is_some()
    );
    let corrected_leaf = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let corrected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
    assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
}
