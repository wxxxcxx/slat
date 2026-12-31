//! AX focus reads that must not move the Visible Space or the backdrop.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn ax_focus_in_an_invisible_space_keeps_the_visible_space_and_backdrop() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .expect("Space 8 is known")
            .all_window_ids(),
        vec![LogicalWindowId(2)]
    );
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();
    let focus_before = host.focused_window_id();

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focused_window_id(),
        focus_before,
        "focus ownership must not move to the invisible Space"
    );
    assert!(
        !world.borrow().backdrop_spaces.contains(&Some(SpaceId(8))),
        "the focus backdrop must never be presented on the invisible Space"
    );
}

#[test]
fn background_focus_in_an_invisible_space_cannot_move_the_current_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Window 2 tiles in Space 7, then moves to the known but hidden Space 8.
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_now = Some(WindowId(2));
    let moved = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );
    assert_eq!(
        moved,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    // Space 7 keeps a different Focus Owner, so only the background fact could
    // drag the current Space to 8.
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().latest_focused = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "a background focus fact in a hidden Space must not move the current Space"
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus ownership must stay on the visible Space"
    );
    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "the background path must not present a hidden Space's backdrop: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn ax_focus_in_a_visible_space_still_updates_focus_and_its_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focus_event_for_test(),
        Some(WindowId(1)),
        "the live fact moved, but only FocusChanged writes the trace"
    );
    assert_eq!(
        host.focus_guard.focus_display_id,
        Some(DisplayId("test".into())),
        "a visible-Space focus still records the display that shows it"
    );
}
