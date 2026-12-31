//! Adopting system and application activation into the Focus Owner.

use super::super::*;

/// An unreadable live focus fact leaves the focus event trace alone and reuses
/// the existing bounded retry and one-diagnostic contract.
#[test]
fn an_unreadable_live_focus_read_schedules_one_bounded_retry_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    let unreadable_reports = || {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count()
    };
    let reported_before = unreadable_reports();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().fail_focused_now = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "an unreadable live read is not evidence that focus moved, and only          FocusChanged writes the trace"
    );
    assert_eq!(
        unreadable_reports(),
        reported_before + 1,
        "one failure episode reports one diagnostic"
    );
    assert_eq!(
        host.focus_guard.focus_read_retries, 1,
        "the unreadable fact schedules exactly one bounded retry"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&slat_engine::DirtyReason::FocusUnreadable)
            .copied(),
        Some(1),
        "the retry is scheduled through the existing unreadable-focus reason"
    );
}

#[test]
fn system_activation_points_the_engine_at_the_live_focused_space_without_recording_focus() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().focused_now = Some(WindowId(3));
    world.borrow_mut().snapshot_pending = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the engine follows the live focus to its Space without waiting for a snapshot"
    );
    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "adoption never writes the trace; only FocusChanged does"
    );
    let backdrop = world.borrow();
    let last = backdrop
        .backdrop
        .last()
        .expect("the tick presented a backdrop");
    assert!(
        last.as_ref()
            .is_some_and(|surfaces| surfaces.iter().all(|surface| {
                surface.key == slat_platform_api::legacy::BackdropSurfaceKey::Focused
                    && surface.state == slat_platform_api::legacy::BackdropState::Focused
            })),
        "the full-state tick derives only the focused band from the unchanged focus trace: adoption never wrote it"
    );
}

/// The click that activates an application must move the Focus Owner in the
/// same event turn, not on the next reconcile after a full AX inventory
/// capture. The snapshot generation still names the previous owner here; only
/// the live read names the clicked window.
#[test]
fn application_activation_adopts_the_live_focus_without_waiting_for_a_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().backdrop.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the live focus fact must be adopted in the event handler itself"
    );
    assert!(
        world
            .borrow()
            .backdrop
            .last()
            .and_then(|entry| entry.as_ref())
            .is_some_and(|surfaces| surfaces
                .iter()
                .any(|surface| surface.state == slat_platform_api::legacy::BackdropState::Focused)),
        "the backdrop pass runs before any reconcile and carries the focused border"
    );
}

/// The engine loop keeps calling the pending-snapshot fast path for as long as
/// the next generation is being captured. That path must not re-adopt the
/// previous application's retained fact and undo the live answer.
#[test]
fn a_live_focus_adoption_is_not_undone_by_a_stale_background_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().latest_focused = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    for _ in 0..3 {
        host.on_tick();
        assert_eq!(
            host.focused_window_id(),
            Some(WindowId(2)),
            "the retained fact must follow the live read, not revert to the old owner"
        );
    }
}

/// An unreadable live read must not steal focus; the reconcile the event
/// schedules still adopts the fresh fact.
#[test]
fn an_unreadable_live_focus_read_keeps_the_previous_owner_until_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().fail_focused_now = true;
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "an unreadable live read is not evidence that focus moved"
    );

    world.borrow_mut().fail_focused_now = false;
    host.on_tick();
    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "a readable background fact points the engine at a Space and never at a \
         new Focus Owner: only FocusChanged writes the trace"
    );
}

#[test]
fn system_activation_without_a_background_focus_fact_keeps_the_previous_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unknown focus fact must never guess a new Focus Owner"
    );
}

#[test]
fn system_activation_fast_path_still_requeues_the_full_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(
        host.focus_event_for_test(),
        None,
        "no FocusChanged event has arrived, so no window owns focus by trace"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&slat_engine::DirtyReason::ApplicationActivated)
            .copied(),
        Some(1),
        "the early focus adoption must not consume the dirty mark"
    );

    assert!(
        !host.scheduler.dirty_reason_counts().is_empty(),
        "the clock must retain the dirty mark while the snapshot is pending"
    );
    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert!(
        world.borrow_mut().snapshot_commits > 0,
        "the next snapshot must run the full reconcile and commit"
    );
}
