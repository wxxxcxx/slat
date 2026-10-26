use super::{TEST_DISPLAY_HEIGHT, TEST_DISPLAY_WIDTH, TestHarness, find_window_entity};
use crate::commands::{Action, Direction, FocusStep, Operation};
use crate::ecs::FocusedMarker;
use crate::ecs::layout::{Column, LayoutStrip, WindowItem};
use crate::ecs::params::Windows;
use crate::ecs::reconcile::WindowUnavailable;
use crate::events::Event;
use crate::manager::Window;
use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::With;

#[test]
fn directional_navigation_skips_retained_unavailable_middle_window() {
    for (start, operation, expected) in [
        (2, Operation::Focus(Direction::West), 0),
        (0, Operation::Focus(Direction::East), 2),
        (2, Operation::Focus(Direction::First), 0),
        (0, Operation::Focus(Direction::Last), 2),
        (0, Operation::Focus(Direction::Nth(1)), 2),
        (0, Operation::FocusStep(FocusStep::Next), 2),
        (2, Operation::FocusStep(FocusStep::Previous), 0),
    ] {
        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(20);
        let unavailable = find_window_entity(1, harness.world());
        harness.mock_state.os_withdraw_window(1);
        harness.world().write_message(Event::SpaceChanged);
        harness.pump_frames(2);
        assert!(
            harness
                .world()
                .get::<WindowUnavailable>(unavailable)
                .is_some()
        );
        let world = harness.world();
        assert!(
            world
                .query::<&LayoutStrip>()
                .iter(world)
                .any(|strip| strip.contains(unavailable))
        );
        harness.mock_state.focus_window(start);
        harness.world().write_message(Event::window_focused(start));
        harness.pump_frames(5);
        harness.world().write_message(Event::ActionRequested {
            action: Action::Window(operation),
        });
        harness.pump_frames(10);
        let target = find_window_entity(expected, harness.world());
        assert!(
            harness.world().get::<FocusedMarker>(target).is_some(),
            "directional navigation stopped at the unavailable middle identity"
        );
    }
}

#[test]
fn navigation_projection_preserves_stack_and_tab_structure_without_mutating_layout() {
    let mut harness = TestHarness::new().with_windows(6);
    harness.pump_frames(20);
    let entities = (0..6)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    harness.mock_state.os_withdraw_window(1);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(2);
    let mut original = LayoutStrip::new(super::TEST_WORKSPACE_ID);
    original.append_column(Column::of_items(vec![
        WindowItem::single(entities[0]),
        WindowItem::group(&[entities[1], entities[2], entities[3]]).unwrap(),
        WindowItem::single(entities[4]),
    ]));
    original.append(entities[5]);
    let retained = original.clone();
    let projected = harness
        .world()
        .run_system_once(move |windows: Windows| windows.navigable_strip(&original))
        .unwrap();
    assert!(retained.contains(entities[1]));
    assert!(!projected.contains(entities[1]));
    assert_eq!(projected.len(), 2);
    assert_eq!(
        projected.tab_group(entities[2]),
        Some(vec![entities[2], entities[3]])
    );
    assert_eq!(projected.index_of(entities[4]).unwrap(), 0);
    assert_eq!(
        projected.right_neighbour(entities[4], None),
        Some(entities[5])
    );
}

fn window_frame(harness: &mut TestHarness, id: i32) -> bevy::math::IRect {
    let entity = find_window_entity(id, harness.world());
    harness
        .world()
        .run_system_once(move |windows: Windows| windows.observed_frame(entity))
        .unwrap()
        .unwrap_or_else(|| panic!("window {id} has no frame"))
}

fn focused_ids(harness: &mut TestHarness) -> Vec<i32> {
    let world = harness.world();
    world
        .query_filtered::<&Window, With<FocusedMarker>>()
        .iter(world)
        .map(|window| window.id())
        .collect()
}

/// With no focused window, directional focus starts at the screen centre and
/// selects the nearest window in the pressed direction.
///
/// Discriminating: before this change the command refused with
/// `no_focused_window` and no window received focus.
#[test]
fn directional_focus_starts_at_the_screen_centre_without_a_focused_window() {
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);

    let centre = bevy::math::IVec2::new(TEST_DISPLAY_WIDTH / 2, TEST_DISPLAY_HEIGHT / 2);
    let left = window_frame(&mut harness, 0);
    let right = window_frame(&mut harness, 1);
    assert!(
        left.center().x < centre.x,
        "precondition: the left column is west of the screen centre, got {left:?}"
    );
    assert!(
        right.center().x > centre.x,
        "precondition: the right column is east of the screen centre, got {right:?}"
    );
    assert!(
        focused_ids(&mut harness).is_empty(),
        "precondition: no focus"
    );

    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::Focus(Direction::East)),
    });
    harness.pump_frames(10);

    assert_eq!(
        focused_ids(&mut harness),
        vec![1],
        "East from the screen centre must reach the east column"
    );
}

/// A compass direction with no window in its cone refuses instead of picking a
/// convenience target.
#[test]
fn directional_focus_from_the_screen_centre_has_no_fallback_pick() {
    let mut harness = TestHarness::new().with_windows(2).without_focused_window();
    harness.pump_frames(30);

    harness.world().write_message(Event::ActionRequested {
        action: Action::Window(Operation::Focus(Direction::North)),
    });
    harness.pump_frames(10);

    assert!(
        focused_ids(&mut harness).is_empty(),
        "nothing lies north of the screen centre, so nothing may be focused"
    );
}
