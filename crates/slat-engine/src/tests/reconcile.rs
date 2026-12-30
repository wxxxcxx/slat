use crate::reconcile::{DirtyReason, ManualReconcileOutcome, ReconcileGate, ReconcileScheduler};

#[test]
fn events_only_mark_dirty_until_flush() {
    let mut scheduler = ReconcileScheduler::new();
    assert!(scheduler.take_for_tick().is_none());

    scheduler.mark_dirty(DirtyReason::WindowMoved);
    scheduler.mark_dirty(DirtyReason::WindowMoved);
    let mark = scheduler.take_for_tick().expect("the first tick runs");
    assert!(mark.contains(DirtyReason::WindowMoved));
    assert!(
        scheduler.take_for_tick().is_none(),
        "duplicate facts coalesce"
    );
}

#[test]
fn dirty_reason_counts_survive_flush_and_count_repeated_fact_churn() {
    let mut scheduler = ReconcileScheduler::new();
    scheduler.mark_dirty(DirtyReason::WindowAppeared);
    scheduler.mark_dirty(DirtyReason::WindowVanished);
    scheduler.mark_dirty(DirtyReason::WindowAppeared);
    let _ = scheduler.take_for_tick();

    scheduler.mark_dirty(DirtyReason::WindowAppeared);

    let counts = scheduler.dirty_reason_counts();
    assert_eq!(counts.get(&DirtyReason::WindowAppeared), Some(&3));
    assert_eq!(counts.get(&DirtyReason::WindowVanished), Some(&1));
}

#[test]
fn closed_gates_keep_the_mark_until_both_open() {
    let mut scheduler = ReconcileScheduler::new();
    scheduler.set_gate(ReconcileGate::Settling, false);
    scheduler.set_gate(ReconcileGate::Dragging, false);
    scheduler.mark_dirty(DirtyReason::WindowResized);

    assert!(scheduler.take_for_tick().is_none());
    scheduler.set_gate(ReconcileGate::Settling, true);
    assert!(scheduler.take_for_tick().is_none());
    scheduler.set_gate(ReconcileGate::Dragging, true);
    assert!(
        scheduler
            .take_for_tick()
            .expect("tick after gates open")
            .contains(DirtyReason::WindowResized)
    );
}

#[test]
fn manual_reconcile_returns_ran_queued_or_disabled_without_losing_marks() {
    let mut scheduler = ReconcileScheduler::new();
    assert_eq!(
        scheduler.request_manual(false),
        ManualReconcileOutcome::Disabled
    );

    scheduler.set_gate(ReconcileGate::Dragging, false);
    assert_eq!(
        scheduler.request_manual(true),
        ManualReconcileOutcome::Queued
    );
    assert!(
        scheduler.take_for_tick().is_none(),
        "a queued manual request cannot bypass a closed gate"
    );

    scheduler.set_gate(ReconcileGate::Dragging, true);
    assert!(
        scheduler
            .take_for_tick()
            .expect("queued manual request leaves a dirty mark")
            .contains(DirtyReason::ManualReconcile)
    );

    assert_eq!(scheduler.request_manual(true), ManualReconcileOutcome::Ran);
    assert!(
        scheduler.take_for_tick().is_none(),
        "a manual run clears only the mark it starts with"
    );
}

#[test]
fn a_fact_arriving_during_a_flush_is_left_for_the_next_tick() {
    let mut scheduler = ReconcileScheduler::new();
    scheduler.mark_dirty(DirtyReason::WindowAppeared);
    let _running_mark = scheduler.take_for_tick().expect("first tick starts");
    scheduler.mark_dirty(DirtyReason::WindowMoved);

    assert!(
        scheduler
            .take_for_tick()
            .expect("the second tick sees the mid-flush fact")
            .contains(DirtyReason::WindowMoved)
    );
}

#[test]
fn requeue_for_tick_preserves_reasons_without_recounting() {
    let mut scheduler = ReconcileScheduler::new();
    scheduler.mark_dirty(DirtyReason::WindowMoved);
    let mark = scheduler.take_for_tick().expect("dirty mark taken");
    scheduler.requeue_for_tick(mark);

    assert_eq!(
        scheduler
            .dirty_reason_counts()
            .get(&DirtyReason::WindowMoved)
            .copied(),
        Some(1)
    );
    assert!(
        scheduler
            .take_for_tick()
            .expect("requeued mark survives to next tick")
            .contains(DirtyReason::WindowMoved)
    );
}

/// Item #131's origin mapping: each removal entry animates the survivors,
/// the display/manual entries keep their ticket-05 origins, and a plain
/// move/resize churn stays Background-instant even when it shares a mark
/// with an animatable reason (priority is fixed, not "any reason wins
/// over Background" — but noise alone never lifts the origin).
#[test]
fn dirty_marks_pick_their_pass_origin_by_reason() {
    use crate::PassOrigin;

    let mark_of = |reasons: &[DirtyReason]| {
        let mut scheduler = ReconcileScheduler::new();
        for reason in reasons {
            scheduler.mark_dirty(*reason);
        }
        scheduler
            .take_for_tick()
            .map(|mark| mark.pass_origin())
            .unwrap_or(PassOrigin::Background)
    };
    // The removal entries (item #131).
    assert_eq!(
        mark_of(&[DirtyReason::WindowVanished]),
        PassOrigin::WindowGone
    );
    assert_eq!(
        mark_of(&[DirtyReason::WindowMinimized]),
        PassOrigin::WindowGone
    );
    assert_eq!(
        mark_of(&[DirtyReason::ApplicationHidden]),
        PassOrigin::WindowGone
    );
    assert_eq!(
        mark_of(&[DirtyReason::ApplicationTerminated]),
        PassOrigin::WindowGone
    );
    // The ticket-05 entries keep their origins.
    assert_eq!(
        mark_of(&[DirtyReason::DisplaysChanged]),
        PassOrigin::DisplayReflow
    );
    assert_eq!(
        mark_of(&[DirtyReason::ManualReconcile]),
        PassOrigin::Reconcile
    );
    // Event-storm noise and unrelated facts stay instant.
    assert_eq!(mark_of(&[DirtyReason::WindowMoved]), PassOrigin::Background);
    assert_eq!(
        mark_of(&[DirtyReason::WindowResized]),
        PassOrigin::Background
    );
    assert_eq!(
        mark_of(&[DirtyReason::ApplicationActivated]),
        PassOrigin::Background
    );
    assert_eq!(mark_of(&[]), PassOrigin::Background);
    // A removal plus move noise in one mark still animates once — the
    // coalesced pass carries the animatable reason.
    assert_eq!(
        mark_of(&[DirtyReason::WindowMoved, DirtyReason::WindowVanished]),
        PassOrigin::WindowGone
    );
}
