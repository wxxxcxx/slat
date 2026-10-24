use bevy::prelude::World;

use crate::assert_window_size;
use crate::ecs::{Initializing, NativeWindowSizeRange};
use crate::manager::{Size, WindowSizeRange};

use super::*;

fn range(min_width: i32, max_width: i32) -> WindowSizeRange {
    WindowSizeRange {
        min: Size::new(min_width, 0),
        max: Size::new(max_width, i32::MAX),
    }
}

fn native_range(world: &mut World, window_id: crate::platform::WinID) -> NativeWindowSizeRange {
    let entity = find_window_entity(window_id, world);
    *world
        .get::<NativeWindowSizeRange>(entity)
        .expect("every tracked window carries a native range state")
}

#[test]
fn first_some_observation_is_known_and_constrains_the_first_layout() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(range(700, i32::MAX));
    });

    harness.pump_frames(20);

    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Known(range(700, i32::MAX))
    );
    assert_window_size!(
        harness.world(),
        0,
        700,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );
}

#[test]
fn first_none_observation_is_known_unbounded_and_does_not_stall_layout() {
    let mut harness = TestHarness::new().with_windows(1);

    harness.pump_frames(20);

    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::KnownUnbounded
    );
    assert_window_size!(
        harness.world(),
        0,
        TEST_WINDOW_WIDTH,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );
}

#[test]
fn failed_first_size_range_read_blocks_native_geometry_until_retry() {
    let harness = TestHarness::new();
    harness.mock_state.fail_window_size_range_reads(1);
    let mut harness = harness.with_window(0, |window| {
        window.native_size_range = Some(range(700, i32::MAX));
    });

    for _ in 0..10 {
        harness.pump_frames(1);
        if !harness.world().contains_resource::<Initializing>() {
            break;
        }
    }
    harness.pump_frames(2);

    assert_eq!(harness.mock_state.window_size_range_read_attempts(), 1);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Unknown
    );
    assert_eq!(
        harness.mock_state.frame_write_attempts(0),
        0,
        "layout wrote native geometry before the first constraint read succeeded"
    );

    harness.pump_frames(21);
    assert_eq!(harness.mock_state.window_size_range_read_attempts(), 2);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Known(range(700, i32::MAX))
    );
    assert_window_size!(
        harness.world(),
        0,
        700,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );
}

#[test]
fn periodic_refresh_applies_later_floor_and_ceiling_changes() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);
    assert_window_size!(
        harness.world(),
        0,
        TEST_WINDOW_WIDTH,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = Some(range(650, 900)));
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        650,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness.mock_state.fail_window_size_range_reads(1);
    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = Some(range(500, 600)));
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        650,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        500,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = Some(range(0, 320)));
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        320,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );
}
