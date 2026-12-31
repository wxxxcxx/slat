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
            .get(&slat_engine::DirtyReason::FocusUnreadable)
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

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the invisible focus is diagnosed");

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "the same (focused_space, current_space) pair is diagnosed only once"
    );
}

/// Ticket 04, acceptance: the 60 Hz tick path never asks the system for focus.
///
/// Every command and every display/snapshot query may read it; a plain engine
/// loop iteration must not, because the tick's focus comes from the event
/// trace. The fake counts the live reads, so this is a behavioural assertion
/// rather than a code-reading convention.
#[test]
fn the_sixty_hertz_tick_never_reads_the_live_focus_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));

    let reads_before = world.borrow().live_focus_reads;
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    for _ in 0..12 {
        host.on_tick();
    }
    assert_eq!(
        world.borrow().live_focus_reads,
        reads_before,
        "the tick path must take focus from the event trace, never from a live read"
    );
}
