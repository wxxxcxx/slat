use bevy::prelude::World;

use crate::assert_window_size;
use crate::ecs::{Initializing, NativeWindowSizeRange};
use crate::manager::{Size, WindowSizeRange, WindowSizeRangeObservation};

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

fn pump_until_initialized(harness: &mut TestHarness) {
    for _ in 0..10 {
        harness.pump_frames(1);
        if !harness.world().contains_resource::<Initializing>() {
            break;
        }
    }
    assert!(
        !harness.world().contains_resource::<Initializing>(),
        "startup did not settle"
    );
    harness.pump_frames(2);
}

fn assert_no_native_geometry_writes(harness: &TestHarness, window_id: crate::platform::WinID) {
    assert!(
        harness
            .mock_state
            .requested_frame_series(window_id)
            .is_empty(),
        "an unknown native range must block set_frame, reposition, and resize_preserving_origin"
    );
    assert_eq!(harness.mock_state.frame_write_attempts(window_id), 0);
    assert_eq!(harness.mock_state.position_write_attempts(window_id), 0);
    assert_eq!(harness.mock_state.resize_write_attempts(window_id), 0);
}

#[test]
fn first_bounded_observation_is_known_and_constrains_the_first_layout() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(700, i32::MAX)));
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
fn first_unbounded_observation_is_known_unbounded_and_does_not_stall_layout() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Unbounded);
    });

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
fn failed_first_size_range_read_blocks_all_native_geometry_until_retry() {
    let harness = TestHarness::new();
    harness.mock_state.fail_window_size_range_reads(1);
    let mut harness = harness.with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(700, i32::MAX)));
    });

    pump_until_initialized(&mut harness);

    assert_eq!(harness.mock_state.window_size_range_read_attempts(), 1);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Unknown
    );
    assert_no_native_geometry_writes(&harness, 0);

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
fn missing_first_size_range_record_blocks_all_native_geometry_until_retry() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = None;
    });

    pump_until_initialized(&mut harness);

    assert_eq!(harness.mock_state.window_size_range_read_attempts(), 1);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Unknown
    );
    assert_no_native_geometry_writes(&harness, 0);

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(700, i32::MAX)));
    });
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
fn unusable_first_size_range_record_blocks_all_native_geometry_until_retry() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Unusable);
    });

    pump_until_initialized(&mut harness);

    assert_eq!(harness.mock_state.window_size_range_read_attempts(), 1);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Unknown
    );
    assert_no_native_geometry_writes(&harness, 0);

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(700, i32::MAX)));
    });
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
fn refresh_unusable_and_missing_records_keep_the_last_known_range() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(700, i32::MAX)));
    });
    harness.pump_frames(20);
    assert_window_size!(
        harness.world(),
        0,
        700,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Unusable);
    });
    harness.pump_frames(21);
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

    harness
        .mock_state
        .update_window(0, |window| window.native_size_range = None);
    harness.pump_frames(21);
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

    harness.mock_state.fail_window_size_range_reads(1);
    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(500, 600)));
    });
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        700,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness.pump_frames(21);
    assert_eq!(
        native_range(harness.world(), 0),
        NativeWindowSizeRange::Known(range(500, 600))
    );
    assert_window_size!(
        harness.world(),
        0,
        500,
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

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(650, 900)));
    });
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        650,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );

    harness.mock_state.fail_window_size_range_reads(1);
    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(500, 600)));
    });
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

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range(0, 320)));
    });
    harness.pump_frames(21);
    assert_window_size!(
        harness.world(),
        0,
        320,
        TEST_DISPLAY_HEIGHT - TEST_MENUBAR_HEIGHT
    );
}
