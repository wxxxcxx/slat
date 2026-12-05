//! Background focus adoption driven by a changed focused window.

use super::super::*;

#[test]
fn background_focus_adoption_follows_a_changed_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(2)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "the early path must adopt the latest background focused fact"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(1)))
    );
}

#[test]
fn background_focus_adoption_raises_the_floating_layer_like_the_slow_path() {
    let (mut host, world, _, floating) = host_with_dialog();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().raised.clear();
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(floating);

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(floating));
    assert!(
        world.borrow().raised.contains(&floating),
        "a floating focus adopted from background facts must still be raised"
    );
}

#[test]
fn background_focus_adoption_ignores_suppressed_system_focus_until_the_pointer_moves() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    host.focus_guard.suppressed_system_focus = Some((WindowId(2), world.borrow().pointer));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a refused activation must not reclaim focus before the pointer moves"
    );
}

#[test]
fn background_focus_adoption_clears_suppression_when_a_new_focus_wins() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    host.focus_guard.suppressed_system_focus = Some((WindowId(2), Point::new(50.0, 50.0)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.focus_guard.suppressed_system_focus, None,
        "adopting a new focus fact must release the stale suppression"
    );
}
