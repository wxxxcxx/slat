//! Background focus adoption driven by a changed focused window.

use super::super::*;

#[test]
fn background_focus_adoption_follows_a_changed_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(2)),
        "a background fact never rewrites the focus event trace"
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
        "adopting the background focus keeps the resident focused border on the live tiled window"
    );
}

#[test]
fn background_focus_adoption_raises_the_floating_layer_like_the_slow_path() {
    let (mut host, world, _, floating) = host_with_dialog();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().raised.clear();
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(floating);

    // The pending-snapshot fast path is the background-fact path: no live
    // read runs, so the retained fact still names the floating window.
    host.adopt_focus_from_background_fact();

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "the background fact raises the Floating Layer; it does not move the trace"
    );
    assert!(
        world.borrow().raised.contains(&floating),
        "a floating focus adopted from background facts must still be raised"
    );
}

#[test]
fn a_background_focus_fact_never_rewrites_the_focus_event_trace() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "only FocusChanged writes the trace; a background fact must not"
    );
}

#[test]
fn a_new_focus_event_replaces_the_trace_without_a_pointer_check() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    // The focus trace still names 1: the background fact pointed the engine
    // at the Space, but only the system's own event may move the trace.
    assert_eq!(host.focus_event_for_test(), Some(WindowId(1)));
}
