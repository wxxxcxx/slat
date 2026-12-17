//! Dirty marks, tick gating and the completed-reconcile counter.

use super::super::*;
use spool_domain::LogicalWindowId;

#[test]
fn engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles() {
    let mut host = host();
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let status = host.engine_loop_status(spool_ipc::EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.0,
        completed_loops: 10,
        overrun_loops: 0,
        last_frame_milliseconds: 1.0,
        max_frame_milliseconds: 2.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    });

    assert_eq!(status.dirty_reason_counts.get("windowAppeared"), Some(&2));
    assert_eq!(status.dirty_reason_counts.get("windowVanished"), Some(&1));
    assert_eq!(status.completed_reconciles, 1);
}

/// A pass that could not read the display inventory read no membership fact,
/// so it is not a completed reconcile. Counting it would tell the user the
/// engine had converged while it is still retrying (ADR-0032 constraint 3).
/// The stable display failure still must not leave a membership retry mark:
/// the display/Space event sources own it.
#[test]
fn a_tick_without_a_readable_display_inventory_does_not_count_a_completed_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read no membership fact is not a completed reconcile"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "visible display Spaces unreadable"),
        "the unreadable inventory is still diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stable display inventory failure must not schedule a membership retry"
    );
}

/// The complementary half: an unreadable membership read is a pass the engine
/// must retry, and it also must not count as completed.
#[test]
fn a_tick_with_unreadable_membership_facts_does_not_count_a_completed_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_windows = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass is not a completed reconcile"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "an unreadable membership read still schedules the retry"
    );

    world.borrow_mut().fail_windows = false;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles,
        completed_before + 1,
        "a readable pass counts"
    );
}

/// One Space's unreadable membership leaves the pass unfinished even though a
/// sibling Space was readable and still reconciled: the user must not be told
/// the whole pass converged, and the failed Space still owns the retry.
#[test]
fn a_tick_that_reads_only_some_visible_spaces_does_not_count_a_completed_reconcile() {
    let readable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(readable), live_window(unreadable)];
    world.borrow_mut().spaces =
        HashMap::from([(readable, vec![SpaceId(1)]), (unreadable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;
    let target = world.borrow().frames[&readable];

    world
        .borrow_mut()
        .frames
        .insert(readable, Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().fail_windows_for_display = Some(DisplayId("right".into()));
    host.on_window_fact(WindowFactChange::Vanished(unreadable));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read only some Spaces is not a completed reconcile"
    );
    assert_eq!(
        world.borrow().frames.get(&readable).copied(),
        Some(target),
        "the readable Space still reconciles its membership and layout"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "the unreadable Space still owns the retry"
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
            .get(LogicalWindowId(2))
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
