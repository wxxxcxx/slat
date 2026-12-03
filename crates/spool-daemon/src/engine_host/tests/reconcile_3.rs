use super::*;

#[test]
fn a_queued_manual_reconcile_also_rearms_a_clamped_window() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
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
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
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
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame not as requested on consecutive passes"
    }));
    world.borrow_mut().clamp_frames_to = None;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().writes > writes);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}

#[test]
fn hidden_space_floating_containers_stay_out_of_the_tiling_tree_during_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.add_floating_window(WindowId(9));
    assert_eq!(
        host.spaces.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );

    let _ = host.request_reconcile();

    assert!(
        !host
            .spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(9))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn dirty_tick_waits_for_window_snapshot_without_losing_or_recounting_dirty_reasons() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_tick();

    let reconciles_before = host.completed_reconciles;
    let prepares_before = world.borrow().snapshot_prepares;
    let reads_before = world.borrow().reads;
    let commits_before = world.borrow().snapshot_commits;
    world.borrow_mut().snapshot_pending = true;

    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 1);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(world.borrow().reads, reads_before);
    assert_eq!(world.borrow().snapshot_commits, commits_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 2);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(world.borrow().reads > reads_before);
    assert!(world.borrow().snapshot_commits > commits_before);

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);

    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before_manual = world.borrow().snapshot_commits;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().snapshot_ensures > ensures_before);
    assert!(world.borrow().snapshot_commits > commits_before_manual);
}

pub(crate) fn three_proxied_windows_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: (1..=3).map(|id| live_window(WindowId(id))).collect(),
        limits: (1..=3)
            .map(|id| {
                (
                    WindowId(id),
                    WindowLimits {
                        min_width: Some(1_500.0),
                        min_height: Some(1_200.0),
                        ..WindowLimits::unconstrained()
                    },
                )
            })
            .collect(),
        spaces: (1..=3)
            .flat_map(|id| {
                [
                    (WindowId(id), vec![SpaceId(7)]),
                    (standin_window_number(WindowId(id)), vec![pinned_space]),
                ]
            })
            .collect(),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

#[test]
fn one_reconcile_rebuilds_at_most_two_standins_and_the_next_one_finishes_the_rest() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(three_proxied_windows_world(SpaceId(8)), standins.clone());
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "present:2", "present:3"]
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
        ],
        "one reconcile rebuilds at most two stand-ins"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::StandinRebuildPending)
            .copied(),
        Some(1),
        "the stand-in left over the per-tick budget marks the next reconcile dirty"
    );

    // The two rebuilt stand-ins land in their expected Space; the third is
    // still waiting for the budget.
    for id in [1, 2] {
        world
            .borrow_mut()
            .spaces
            .insert(standin_window_number(WindowId(id)), vec![SpaceId(7)]);
    }
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
            "present:3",
        ],
        "the next reconcile consumes the remaining pending rebuild"
    );
}

#[test]
fn rects_differing_exactly_at_the_tolerance_boundary_stay_untouched() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // 1pt of origin drift and exactly 2pt on each size dimension is inside the
    // tolerances, so the stand-in counts as consistent.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 1.0,
            expected.origin.y - 1.0,
            expected.size.width + 2.0,
            expected.size.height - 2.0,
        ),
    );

    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        standins.presentations.borrow().len(),
        1,
        "a frame inside the tolerance never triggers a rewrite"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        2,
        "the comparison runs on every reconcile even when it finds nothing"
    );
    assert!(standin_rect_events(&diagnostics).is_empty());
}

#[test]
fn a_move_recorded_outside_the_sync_pass_marks_the_scheduler_dirty() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    // Establish the baseline with only the startup window present.
    host.sync_windows(spool_domain::PassOrigin::Background);
    let _ = host.scheduler.take_for_tick();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let display = desktop.state().borrow().displays[0].clone();

    // The focus-display adoption path evaluates rules without a following
    // reconcile; the Pending move must still schedule its dispatch pass.
    host.apply_window_rules(&display);

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Pending)
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a pending move schedules a pass");
    assert!(
        mark.contains(spool_domain::DirtyReason::SpaceChanged),
        "{mark:?}"
    );
}
