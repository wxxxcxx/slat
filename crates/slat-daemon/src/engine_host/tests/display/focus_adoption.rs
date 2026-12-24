//! System focus adoption on another visible display.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;

#[test]
fn system_focus_can_adopt_a_window_on_another_visible_display() {
    let left = WindowId(51);
    let right = WindowId(52);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(left), live_window(right)];
    world.borrow_mut().spaces =
        HashMap::from([(left, vec![SpaceId(1)]), (right, vec![SpaceId(2)])]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(1)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(2)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().focused_window = Some(right);

    // The 60 Hz tick reads no focus fact: a snapshot alone never moves the
    // engine to another display's Space.
    host.on_tick();
    assert_eq!(host.spaces.current_space(), Some(SpaceId(1)));

    // The `FocusChanged` event the system sends for that window does.
    host.on_system_event(SystemEvent::FocusChanged(Some(right)));
    host.on_tick();
    assert_eq!(host.spaces.current_space(), Some(SpaceId(2)));
    assert_eq!(host.focus_event_for_test(), Some(right));
}

/// First adoption does not correct the user's placement: a new window that
/// already sits where its owner display's layout puts it is not written, and
/// the layout is computed from that display's `visibleFrame` (§2.3).
#[test]
fn first_adoption_writes_no_geometry_and_uses_the_owner_display_frame() {
    let new_window = WindowId(46);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    // The owner display's layout target for a single window: its visible frame
    // inset by the Space padding (6).
    let right = displays[1].visible_frame;
    let target = Rect::new(
        right.origin.x + 6.0,
        right.origin.y + 6.0,
        right.size.width - 12.0,
        right.size.height - 12.0,
    );
    let mut live = live_window(new_window);
    live.window.cg_bounds = Some(right);
    live.frame = Some(target);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.spaces
            .window_space(legacy_surface_to_logical(new_window)),
        Some(SpaceId(2))
    );
    assert_eq!(
        world.borrow().frames[&new_window],
        target,
        "the frame stays on the owning display instead of being pulled left"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "a window already at its owner display's layout target is not rewritten"
    );
}
