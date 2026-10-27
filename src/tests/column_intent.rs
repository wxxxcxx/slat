use super::*;
use crate::commands::Action;
use crate::config::{Config, MainOptions};
use crate::ecs::layout::{LayoutStrip, WidthConstraint, WidthIntent};
use crate::events::Event;
use bevy::prelude::*;
use spool_shared_types::commands::{ColumnWidth, SpaceLayoutOperation};

#[test]
fn increasing_column_width_scrolls_only_the_overflow_into_view() {
    use crate::commands::{Operation, ResizeAxis, ResizeDirection};
    let grow = Action::TargetedWindow {
        window_id: 1,
        operation: Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow,
        },
    };
    for (actions, width, x) in [
        (
            vec![Action::TargetedWindow {
                window_id: 1,
                operation: Operation::SetWidth(0.75),
            }],
            768,
            256,
        ),
        (
            vec![Action::SpaceLayout {
                space_id: Some(TEST_WORKSPACE_ID),
                operation: SpaceLayoutOperation::SetWidth {
                    column: 2,
                    width: ColumnWidth::Points(768.0),
                },
            }],
            768,
            256,
        ),
        (vec![grow.clone()], 502, 400),
        (vec![grow.clone(), grow], 604, 400),
        (
            vec![Action::TargetedWindow {
                window_id: 1,
                operation: Operation::SetWidth(1.5),
            }],
            1536,
            // Wider than the viewport, so `visible` cannot fit it; the structural
            // re-derive puts its right edge on the viewport's right edge.
            -512,
        ),
    ] {
        let mut harness = TestHarness::new().with_windows(2).with_focused_window(1);
        harness.pump_frames(30);
        assert_eq!(
            harness.mock_state.actual_window_frame(1).unwrap().min.x,
            400
        );
        harness.mock_state.take_focus_requests();
        for action in actions {
            harness
                .world()
                .write_message(Event::action_requested(action));
        }
        harness.pump_frames(90);
        let after = harness.mock_state.actual_window_frame(1).unwrap();
        assert_eq!(after.width(), width);
        assert_eq!(after.min.x, x);
        assert!(harness.mock_state.take_focus_requests().is_empty());
        if width <= TEST_DISPLAY_WIDTH {
            assert!(after.max.x <= TEST_DISPLAY_WIDTH);
        }
    }
}

#[test]
fn startup_new_column_preserves_initial_window_width() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.frame = IRect::new(0, 0, 900, TEST_WINDOW_HEIGHT);
    });
    harness.pump_frames(90);
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        900
    );
    let world = harness.world();
    let strip = world
        .query::<&LayoutStrip>()
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(900.0)
    );
}

#[test]
fn native_minimum_expands_the_effective_column_without_rewriting_intent() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
            crate::manager::WindowSizeRange {
                min: crate::manager::Size::new(700, 0),
                max: crate::manager::Size::new(i32::MAX, i32::MAX),
            },
        ));
    });
    harness.pump_frames(30);

    let world = harness.world();
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap();
    let state = strip.column_state(0).unwrap();
    assert_eq!(state.width, WidthIntent::Absolute(400.0));
    let effective = strip.effective_column_width(0).unwrap();
    assert_eq!(effective.slot, 700);
    assert!(effective.constrained);
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        700
    );
}

#[test]
fn native_maximum_narrows_the_effective_column_without_rewriting_intent() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
            crate::manager::WindowSizeRange {
                min: crate::manager::Size::ZERO,
                max: crate::manager::Size::new(300, i32::MAX),
            },
        ));
    });
    harness.pump_frames(30);

    let world = harness.world();
    let mut strips = world.query::<&LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap();
    let state = strip.column_state(0).unwrap();
    assert_eq!(state.width, WidthIntent::Absolute(400.0));
    let effective = strip.effective_column_width(0).unwrap();
    assert_eq!(effective.slot, 300);
    assert!(effective.constrained);
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        300
    );
}

#[test]
fn native_size_constraints_refresh_after_the_window_declaration_changes() {
    let mut harness = TestHarness::new().with_window(0, |window| {
        window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
            crate::manager::WindowSizeRange {
                min: crate::manager::Size::new(700, 0),
                max: crate::manager::Size::new(i32::MAX, i32::MAX),
            },
        ));
    });
    harness.pump_frames(30);
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        700
    );

    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
            crate::manager::WindowSizeRange {
                min: crate::manager::Size::new(900, 0),
                max: crate::manager::Size::new(i32::MAX, i32::MAX),
            },
        ));
    });
    harness.pump_frames(160);

    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        900
    );
}

#[test]
fn late_new_column_preserves_its_own_width_across_config_reload() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(20);
    harness = harness.with_window(1, |window| {
        window.frame = IRect::new(0, 0, 700, TEST_WINDOW_HEIGHT);
    });
    harness.pump_frames(90);
    let config: crate::config::Config = (
        crate::config::MainOptions {
            window_width_presets: vec![0.75],
            ..Default::default()
        },
        vec![],
    )
        .into();
    harness.world().insert_resource(config);
    harness.pump_frames(90);
    for (id, width) in [(0, TEST_WINDOW_WIDTH), (1, 700)] {
        assert_eq!(
            harness.mock_state.actual_window_frame(id).unwrap().width(),
            width
        );
    }
}

fn edit(harness: &mut TestHarness, space: u64, column: usize, width: ColumnWidth) {
    harness
        .world()
        .write_message(Event::action_requested(Action::SpaceLayout {
            space_id: Some(space),
            operation: SpaceLayoutOperation::SetWidth { column, width },
        }));
    harness.world().run_schedule(PreUpdate);
}

/// A retained width edit on a Space the user is not looking at is admitted and
/// realized on that Space's window without activating the Space or moving
/// focus. The earlier superseded edit leaves no separate effect: only the
/// latest intent has a frame to reach the native surface.
#[test]
fn background_latest_intent_realizes_without_activating_the_space_or_focus() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, 77],
        )
        .with_workspace_window(0, 77, |_| {});
    harness.pump_frames(20);
    let window = find_window_entity(0, harness.world());
    let retained = {
        let world = harness.world();
        world
            .query::<(Entity, &LayoutStrip)>()
            .iter(world)
            .find(|(_, strip)| strip.id() == 77)
            .unwrap()
            .0
    };
    let column = harness
        .world()
        .get::<LayoutStrip>(retained)
        .unwrap()
        .column_id(window)
        .unwrap();
    harness.mock_state.take_focus_requests();
    edit(&mut harness, 77, 1, ColumnWidth::Points(800.0));
    edit(&mut harness, 77, 1, ColumnWidth::Points(900.0));
    let strip = harness.world().get::<LayoutStrip>(retained).unwrap();
    assert_eq!(strip.column_state(0).unwrap().id, column);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(900.0)
    );
    assert_eq!(strip.column_state(0).unwrap().intent_revision, 2);
    harness.pump_frames(40);
    // Space 77 stays off screen and unactivated throughout; only its window's
    // retained frame was written.
    assert!(
        harness.mock_state.take_focus_requests().is_empty(),
        "realizing a background layout edit must not move focus"
    );
    assert!(
        harness.mock_state.native_space_intents().is_empty(),
        "realizing a background layout edit must not activate a Space"
    );
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        900,
        "the latest retained intent must reach the invisible Space's window"
    );
}

#[test]
fn background_ratio_survives_an_unknown_viewport() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(10);
    let window = find_window_entity(0, harness.world());
    let mut strip = LayoutStrip::new(77);
    {
        let world = harness.world();
        for mut owner in world.query::<&mut LayoutStrip>().iter_mut(world) {
            owner.remove(window);
        }
    }
    strip.insert_at(0, window);
    let retained = harness.world().spawn(strip).id();
    edit(&mut harness, 77, 1, ColumnWidth::Ratio(0.75));
    let strip = harness.world().get::<LayoutStrip>(retained).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::ViewportRatio(0.75)
    );
    assert_eq!(
        strip.effective_column_width(0),
        Err(crate::ecs::layout::WidthProjectionBlocked::UnknownViewport)
    );
}

#[test]
fn accepted_width_projects_and_constraints_do_not_overwrite_intent() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();
    edit(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        ColumnWidth::Points(800.0),
    );
    let world = harness.world();
    let mut strips = world.query::<&mut LayoutStrip>();
    let mut strip = strips
        .iter_mut(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap();
    let id = strip.column_state(0).unwrap().id;
    strip
        .set_column_constraints(
            id,
            vec![WidthConstraint::Interval {
                min: 1000.0,
                max: 1200.0,
            }],
        )
        .unwrap();
    assert_eq!(strip.effective_column_width(0).unwrap().slot, 1000);
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
    strip.set_column_constraints(id, vec![]).unwrap();
    harness.pump_frames(90);
    let entity = find_window_entity(0, harness.world());
    assert_eq!(
        harness
            .world()
            .get::<crate::ecs::DesiredWindowFrame>(entity)
            .unwrap()
            .0
            .width(),
        800
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn same_width_does_not_advance_intent_revision_and_maximize_restores_raw_variant() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(10);
    edit(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        ColumnWidth::Points(800.0),
    );
    edit(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        ColumnWidth::Points(800.0),
    );
    let world = harness.world();
    let mut strips = world.query::<&mut LayoutStrip>();
    let mut strip = strips
        .iter_mut(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap();
    let state = strip.column_state(0).unwrap();
    assert_eq!(state.intent_revision, 1);
    let id = state.id;
    strip.toggle_full_width(id).unwrap();
    strip.toggle_full_width(id).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
}

#[test]
fn constrained_realization_does_not_turn_external_noise_into_original_intent() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(10);
    edit(
        &mut harness,
        TEST_WORKSPACE_ID,
        1,
        ColumnWidth::Points(800.0),
    );
    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        let id = strip.column_state(0).unwrap().id;
        strip
            .set_column_constraints(
                id,
                vec![WidthConstraint::Interval {
                    min: 1000.0,
                    max: 1200.0,
                }],
            )
            .unwrap();
    }
    harness.pump_frames(90);
    assert_eq!(
        harness.mock_state.actual_window_frame(0).unwrap().width(),
        1000
    );
    harness
        .mock_state
        .os_resize_window(0, IVec2::new(1020, 748));
    harness.pump_frames(30);
    let world = harness.world();
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(800.0)
    );
}

#[test]
fn unavailable_identity_accepts_width_without_a_native_write() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(10);
    harness.mock_state.os_withdraw_window(0);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(5);
    let entity = find_window_entity(0, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(entity)
            .is_some()
    );
    let writes = harness.mock_state.frame_write_attempts(0);
    harness
        .world()
        .write_message(Event::action_requested(Action::TargetedWindow {
            window_id: 0,
            operation: crate::commands::Operation::SetWidth(0.75),
        }));
    harness.world().run_schedule(PreUpdate);
    let world = harness.world();
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::ViewportRatio(0.75)
    );
    assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
}

#[test]
fn wider_than_viewport_native_minimum_tiles_and_scrolls_both_edges() {
    use crate::ecs::Floating;
    use crate::ecs::layout::WidthIntent;
    use crate::position::{ColumnSlot, PositionMode, scroll_range};

    let minimum_width = TEST_DISPLAY_WIDTH + 200;
    let maximum_width = TEST_DISPLAY_WIDTH + 400;
    let mut harness = TestHarness::new().with_window(1, |window| {
        window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
            crate::manager::WindowSizeRange {
                min: crate::manager::Size::new(minimum_width, 100),
                max: crate::manager::Size::new(maximum_width, 500),
            },
        ));
    });
    harness.pump_frames(60);

    let entity = find_window_entity(1, harness.world());
    assert!(
        harness.world().get::<Floating>(entity).is_none(),
        "width overflow must not demote the window"
    );
    assert!(
        harness.world().get::<crate::ecs::Tiling>(entity).is_none(),
        "width overflow must not create a sticky floating record"
    );
    let strip = {
        let world = harness.world();
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .find(|strip| strip.contains(entity))
            .expect("the wide window remains a strip member")
    };
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::Absolute(400.0)
    );
    assert_eq!(
        strip.effective_column_width(0).unwrap().slot,
        minimum_width,
        "the native minimum raises content_width above the viewport"
    );

    let frame = harness
        .mock_state
        .actual_window_frame(1)
        .expect("the wide window has a native frame");
    assert_eq!(
        frame.width(),
        minimum_width,
        "the frame honours the column's content width"
    );

    let viewport = IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT);
    let columns = [ColumnSlot::new(0, minimum_width)];
    let (low, high) = scroll_range(PositionMode::Visible, &columns, viewport);
    assert_eq!(
        (low, high),
        (TEST_DISPLAY_WIDTH - minimum_width, 0),
        "the offset range exposes both the left and right edge"
    );
    assert_eq!(
        low + columns[0].layout_x,
        TEST_DISPLAY_WIDTH - minimum_width,
        "the left edge can be reached"
    );
    assert_eq!(
        high + columns[0].layout_x,
        0,
        "the right edge can also rest exactly at the viewport edge"
    );
    assert_eq!(
        high + columns[0].layout_x + columns[0].width,
        minimum_width,
        "the right edge can be reached"
    );
}

#[test]
fn full_width_command_uses_the_soft_cap_and_its_native_floor() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(30);
    let entity = find_window_entity(0, harness.world());
    let column_id = {
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        strip.column_id(entity).unwrap()
    };
    {
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        strip
            .set_column_constraints(
                column_id,
                vec![WidthConstraint::Interval {
                    min: f64::from(TEST_DISPLAY_WIDTH + 100),
                    max: f64::from(TEST_DISPLAY_WIDTH + 200),
                }],
            )
            .unwrap();
        strip.toggle_full_width(column_id).unwrap();
    }
    harness.pump_frames(30);

    let world = harness.world();
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    assert_eq!(
        strip.column_state(0).unwrap().width,
        WidthIntent::ViewportRatio(1.0),
        "full width is the 100% intent; the soft cap raises its effective width"
    );
    assert_eq!(
        strip.effective_column_width(0).unwrap().slot,
        TEST_DISPLAY_WIDTH + 100,
        "a native floor above the viewport raises the 100% target"
    );
}

fn width_fixture(mode: crate::column_tabs::ColumnDefaultMode) -> (TestHarness, Entity, Entity) {
    let config: Config = (
        MainOptions {
            column_default_mode: Some(mode),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config).with_windows(2);
    harness.pump_frames(15);
    let first = find_window_entity(0, harness.world());
    let strip_entity = harness
        .world()
        .query::<(Entity, &LayoutStrip)>()
        .iter(harness.world())
        .find(|(_, strip)| strip.contains(first))
        .map(|(entity, _)| entity)
        .expect("strip");
    let id = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip")
        .column_state(0)
        .expect("column")
        .id;
    harness
        .world()
        .get_mut::<LayoutStrip>(strip_entity)
        .expect("strip")
        .set_width_intent(id, WidthIntent::ViewportRatio(1.0))
        .expect("width intent");
    (harness, strip_entity, first)
}

#[test]
fn tabs_percentage_uses_the_viewport_and_the_bar_only_adds_extent() {
    let (mut harness, strip_entity, _) = width_fixture(crate::column_tabs::ColumnDefaultMode::Tabs);
    harness.pump_frames(10);
    let strip = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip");
    let bar = strip.column_bar_width(0, strip.height_viewport());
    let effective = strip.effective_column_width(0).expect("width");
    let extent = strip
        .column_extent(0, strip.height_viewport())
        .expect("extent")
        .extent()
        .expect("representable");
    assert_eq!(effective.slot, TEST_DISPLAY_WIDTH);
    assert_eq!(extent, TEST_DISPLAY_WIDTH + bar);
}

#[test]
fn stack_percentage_uses_the_full_viewport() {
    let (mut harness, strip_entity, _) =
        width_fixture(crate::column_tabs::ColumnDefaultMode::Stack);
    harness.pump_frames(10);
    let strip = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip");
    assert_eq!(strip.column_bar_width(0, strip.height_viewport()), 0);
    assert_eq!(
        strip.effective_column_width(0).expect("width").slot,
        TEST_DISPLAY_WIDTH
    );
}

#[test]
fn percentages_are_strictly_monotonic_below_one() {
    let (mut harness, strip_entity, _) = width_fixture(crate::column_tabs::ColumnDefaultMode::Tabs);
    let id = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip")
        .column_state(0)
        .expect("column")
        .id;
    let mut widths = Vec::new();
    for ratio in [0.99, 1.0] {
        harness
            .world()
            .get_mut::<LayoutStrip>(strip_entity)
            .expect("strip")
            .set_width_intent(id, WidthIntent::ViewportRatio(ratio))
            .expect("width intent");
        widths.push(
            harness
                .world()
                .get::<LayoutStrip>(strip_entity)
                .expect("strip")
                .effective_column_width(0)
                .expect("width")
                .slot,
        );
    }
    assert!(widths[0] < widths[1], "99% must be narrower than 100%");
}

#[test]
fn absolute_width_keeps_content_constant_when_tabs_reserves_an_additive_bar() {
    let (mut harness, strip_entity, _) =
        width_fixture(crate::column_tabs::ColumnDefaultMode::Stack);
    let id = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip")
        .column_state(0)
        .expect("column")
        .id;
    harness
        .world()
        .get_mut::<LayoutStrip>(strip_entity)
        .expect("strip")
        .set_width_intent(id, WidthIntent::Absolute(600.0))
        .expect("width intent");
    let stack = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip")
        .column_extent(0, Some(748))
        .expect("stack extent");
    harness
        .world()
        .get_mut::<LayoutStrip>(strip_entity)
        .expect("strip")
        .set_mode_override(id, Some(crate::column_tabs::ColumnMode::Tabs))
        .expect("mode");
    let tabs = harness
        .world()
        .get::<LayoutStrip>(strip_entity)
        .expect("strip")
        .column_extent(0, Some(748))
        .expect("tabs extent");
    assert_eq!(stack.bar_width(), 0);
    assert_eq!(tabs.bar_width(), 28);
    assert_eq!(stack.extent(), Some(600));
    assert_eq!(tabs.extent(), Some(628));
}
