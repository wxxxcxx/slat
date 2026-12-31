//! Manual reconcile: convergence, retries and readback inside one request.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// Ticket 05's event-storm defense: a reconcile with no geometry change calls
/// no stand-in present at all. The effect-skip keeps every window out of the
/// changed set, so the animation layer is zero-cost on a converged desktop.
#[test]
fn a_converged_manual_reconcile_presents_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host =
        host_with_scripted_config(scenario, LayoutConfig::default(), standins.clone().into());
    host.start();
    settle_frame_animations(&mut host);
    writer.writes().borrow_mut().clear();
    standins.clear_flight_recordings();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins.presentations.borrow().is_empty(),
        "no geometry change, no cover: the changed set is empty"
    );
    assert!(standins.presented_windows().is_empty());
    let writes = writer.writes().borrow().clone();
    assert!(
        writes
            .iter()
            .all(|write| { !write.kind.is_park() && !write.kind.is_place() }),
        "no window movement either: {writes:?}"
    );
}

/// Manual Reconcile only lays out the visible Spaces: a window on an
/// invisible Space is never covered, parked or written by that pass, even
/// when its live frame is drifted. (Background `UserDesktop` Spaces have their
/// own instant pre-layout path, covered by `tests/space/bg_layout.rs`.)
///
/// The scripted desktop's own display-Space filter would hide that window
/// before the engine ever decides, so this test disables it: the window really
/// enters the pass and the engine's Visible Space boundary is what keeps it
/// untouched. The visible-Space arm is the control: the same drift there does
/// animate, so the invisible arm's silence is the engine's decision rather
/// than a harness that never looks at the window.
#[test]
fn a_manual_reconcile_leaves_an_invisible_spaces_window_untouched() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    {
        let mut state = desktop_state.borrow_mut();
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        state.ignore_display_space_filter = true;
    }
    let mut host =
        host_with_scripted_config(scenario, LayoutConfig::default(), standins.clone().into());
    host.start();
    settle_frame_animations(&mut host);

    // Drift the background Space's window: if it were laid out it would animate.
    drift_scripted_window(&desktop_state, WindowId(2), 80.0);
    writer.writes().borrow_mut().clear();
    standins.clear_flight_recordings();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != LogicalWindowId(2)),
        "an invisible Space's window gets no stand-in action: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "and no write: {:?}",
        writer.writes().borrow()
    );

    // Control arm: the same drift on a visible Space's window is laid out.
    // Ticket 04: the fitting correction rides the direct-write route — one
    // system-tween Place, no cover, no park (ADR-0044 §1).
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    desktop_state.borrow_mut().ignore_display_space_filter = true;
    let mut host =
        host_with_scripted_config(scenario, LayoutConfig::default(), standins.clone().into());
    host.start();
    settle_frame_animations(&mut host);

    drift_scripted_window(&desktop_state, WindowId(2), -80.0);
    writer.writes().borrow_mut().clear();
    standins.clear_flight_recordings();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    let writes = writer.writes().borrow().clone();
    assert!(
        writes
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.kind.is_place()),
        "a visible Space's drifted window is written back directly with EUI (control arm): {writes:?}"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "drift correction does not park behind a stand-in: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "drift correction creates no stand-in cover: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == LogicalWindowId(1)),
        "the invisible-Space window is untouched"
    );
}

#[test]
fn manual_reconcile_corrects_geometry_before_returning_ran() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let leaf_id = current_view(&host.spaces)
        .spine_tree()
        .find_leaf(LogicalWindowId(1))
        .unwrap()
        .0;
    let expected = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
    let displaced = Rect::new(
        expected.origin.x + 120.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), displaced);
    let writes_before = world.borrow().writes;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    assert_eq!(world.borrow().writes, writes_before + 1);
}

#[test]
fn manual_reconcile_on_a_converged_scripted_desktop_writes_nothing_and_preserves_chain_profile_and_focus()
 {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    settle_frame_animations(&mut host);
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.32,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let chain_before = current_view(&host.spaces).window_chain().clone();
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let focus_before = host.focus_owner();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(writer.writes().borrow().is_empty());
    assert_eq!(current_view(&host.spaces).window_chain(), &chain_before);
    assert_eq!(current_view(&host.spaces).slot_profile(), &profile_before);
    assert_eq!(host.focus_owner(), focus_before);
}

#[test]
fn repeated_scripted_reconcile_has_zero_window_writes() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    settle_frame_animations(&mut host);
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        writer.writes().borrow().is_empty(),
        "repeated reconcile must not rewrite windows already at their target frames"
    );
}

/// Manual Reconcile must not answer `ran` when the membership read failed.
/// The failed pass is deferred, not dropped: the scheduler keeps a retry mark
/// so the next engine loop re-reads through the snapshot gate, and the caller
/// is told the reconcile is retrying.
#[test]
fn manual_reconcile_retries_when_membership_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();

    // Displace a window so a completed reconcile would have to write it.
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_windows = true;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "an unreadable membership must not be reported as a completed reconcile"
    );
    assert_eq!(
        host.completed_reconciles, reconciles_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "no layout may run for a Space whose membership facts could not be read"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("an incomplete manual reconcile must schedule the retry");
    assert!(mark.contains(slat_engine::DirtyReason::ReconcileFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    world.borrow_mut().fail_windows = false;
    let retry_baseline = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, retry_baseline + 1);
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1" || event == "animated-write:1"),
        "the retry reconciles membership and writes the displaced window"
    );
}

/// A Manual Reconcile that cannot read the display inventory never read a
/// membership fact either: it reports `Retrying` and leaves the completion
/// count alone, without scheduling a membership retry the stable display
/// failure does not own.
#[test]
fn manual_reconcile_without_a_readable_display_inventory_stays_retrying_and_uncounted() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "a pass that read no membership fact did not finish"
    );
    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the stable display failure must not leave a membership retry mark"
    );
}

/// The RM-RECON-001 probe asserts that one Manual Reconcile request adds
/// exactly one completed reconcile. A manual pass therefore re-reads through
/// the snapshot gate inside the same request instead of leaving the retry for
/// the engine loop to count as another reconcile.
#[test]
fn manual_reconcile_rereads_membership_inside_the_request() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();

    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(LogicalWindowId(1)).unwrap().0;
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
    settle_frame_animations(&mut host);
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
    settle_frame_animations(&mut host);
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(LogicalWindowId(1))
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
            host.spaces
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(legacy_surface_to_logical(window_id))
                .is_some()
        );
    }

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(8)),
        vec![LogicalWindowId(3), LogicalWindowId(4)],
        "Manual Reconcile must leave members of an unrelated Known Space alone"
    );
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.spaces
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(legacy_surface_to_logical(window_id))
                .is_some(),
            "Manual Reconcile must not clear an unrelated Known Space's layout facts"
        );
    }
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(LogicalWindowId(1))
            .is_some(),
        "the current Known Space keeps its own layout facts"
    );
}

#[test]
fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let leaf_a = slat_platform_api::legacy::ContainerNode::leaf(
        slat_platform_api::legacy::NodeId(101),
        LogicalWindowId(1),
    );
    let leaf_b = slat_platform_api::legacy::ContainerNode::leaf(
        slat_platform_api::legacy::NodeId(102),
        LogicalWindowId(2),
    );
    let root = slat_platform_api::legacy::ContainerNode::Split {
        id: slat_platform_api::legacy::NodeId(103),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.35, 0.65],
    };
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current().tiled(root.clone()),
    );
    let imported_tree = current_view(&host.spaces).spine_tree();
    let imported_leaf = imported_tree.find_leaf(LogicalWindowId(1)).unwrap().0;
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
    let profile = current_view(&host.spaces).slot_profile();
    assert!((profile.ratio(0) - 0.35).abs() < 1e-12);
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .find_leaf(LogicalWindowId(3))
            .is_some()
    );
    let corrected_leaf = current_view(&host.spaces)
        .spine_tree()
        .find_leaf(LogicalWindowId(1))
        .unwrap()
        .0;
    let corrected = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
    assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
}

#[test]
fn a_queued_manual_reconcile_also_rearms_a_clamped_window() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..8 {
        host.on_window_fact(slat_platform_api::legacy::WindowFactChange::Moved(
            WindowId(1),
        ));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    // The user asks for a reconcile while a gesture gate is closed: the pass
    // runs on the next engine loop, and it must still be the user's request.
    host.set_gate(ReconcileGate::Dragging, false);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    world.borrow_mut().clamp_frames_to = None;
    host.set_gate(ReconcileGate::Dragging, true);
    host.on_tick();

    assert!(
        world.borrow().writes > writes_at_rest,
        "the queued manual reconcile rewrites the window the bound had silenced"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().all(|event| event.message
            != "window frame not as requested on consecutive passes"
            || event.fields.get("retryStreak").map(String::as_str) != Some("5")),
        "a re-armed window starts a fresh bounded episode: {events:?}"
    );
}

#[test]
fn manual_reconcile_corrects_geometry_after_a_transient_clamp() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..2 {
        host.on_window_fact(slat_platform_api::legacy::WindowFactChange::Moved(
            WindowId(1),
        ));
        host.on_tick();
    }
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message == "window frame not as requested on consecutive passes"
    }));
    world.borrow_mut().clamp_frames_to = None;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().writes > writes);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}
