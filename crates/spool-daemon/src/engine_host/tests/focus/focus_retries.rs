//! Bounded retries for unreadable focus and repeated invisible-Space reads.

use super::super::*;

/// An unreadable AX focus read must not freeze the Focus Owner silently.
///
/// The engine keeps the previous owner (an unreadable fact is not evidence
/// that focus moved), reports the failure once so it is diagnosable, and
/// schedules a bounded number of retries so a transient AX failure heals
/// without waiting for an unrelated system event.
#[test]
fn unreadable_focus_is_retried_a_bounded_number_of_times_and_reported_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().fail_focused_now = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    for _ in 0..12 {
        host.on_tick();
    }

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "an unreadable focus read must never guess a new Focus Owner"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(1),
        "one failure episode schedules one bounded retry; the retry budget never          turns into a timer"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count(),
        1,
        "a persistent focus failure is reported once, not once per retry"
    );
}

#[test]
fn repeated_ax_focus_in_the_same_invisible_space_is_diagnosed_once() {
    let (mut host, _world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == INVISIBLE_AX_FOCUS_MESSAGE)
            .count()
    };

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the invisible focus is diagnosed");

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "the same (focused_space, current_space) pair is diagnosed only once"
    );
}
