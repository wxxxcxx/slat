use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;

use crate::commands::*;
use crate::config::{Config, MainOptions};
use crate::ecs::column_tabs_presentation::TabsSelectionState;
use crate::ecs::layout::{Column, LayoutStrip, WindowItem};
use crate::ecs::params::ActiveDisplay;
use crate::ecs::window_frame::checked_window_frame;
use crate::ecs::{Bounds, FocusedMarker, FullWidthMarker};
use crate::events::Event;
use crate::manager::{Origin, Size, WindowManager};

fn set_column_width(world: &mut World, entity: Entity, width: f64) {
    let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
    let id = strip.column_id(entity).unwrap();
    strip
        .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(width))
        .unwrap();
}
fn column_width(world: &mut World, entity: Entity) -> crate::ecs::layout::WidthIntent {
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    strip
        .column_state(strip.index_of(entity).unwrap())
        .unwrap()
        .width
}

#[test]
fn maximize_restores_pending_floating_geometry() {
    use crate::ecs::{RepositionMarker, ResizeMarker};
    use crate::tests::find_window_entity;
    let mut harness =
        floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
    let entity = find_window_entity(0, harness.world());
    let world = harness.world();
    let pending = IRect::new(250, 150, 850, 450);
    world
        .entity_mut(entity)
        .insert((RepositionMarker(pending.min), ResizeMarker(pending.size())));
    world.write_message(Event::action_requested(Action::Window(Operation::Maximize)));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.get::<FullWidthMarker>(entity).unwrap().floating_frame,
        Some(pending)
    );
    assert_eq!(world.get::<ResizeMarker>(entity).unwrap().0.x, 1024);
    world.resource_mut::<Messages<Event>>().clear();
    world.write_message(Event::action_requested(Action::Window(Operation::Maximize)));
    world.run_system_once(dispatch_actions).unwrap();
    assert!(world.get::<FullWidthMarker>(entity).is_none());
    assert_eq!(world.get::<ResizeMarker>(entity).unwrap().0, pending.size());
    assert_eq!(
        world.get::<RepositionMarker>(entity).unwrap().0,
        pending.min
    );
}

#[test]
fn maximize_preserves_invalid_floating_restore_frames_without_writes() {
    use crate::ecs::{RepositionMarker, ResizeMarker};
    use crate::tests::find_window_entity;
    for frame in [
        IRect::new(100, 100, 100, 300),
        IRect {
            min: IVec2::new(400, 100),
            max: IVec2::new(100, 300),
        },
        IRect::new(i32::MIN, 100, i32::MAX, 300),
    ] {
        let mut harness =
            floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
        let entity = find_window_entity(0, harness.world());
        let world = harness.world();
        world.entity_mut(entity).insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: Some(frame),
        });
        world.write_message(Event::action_requested(Action::Window(Operation::Maximize)));
        world.run_system_once(dispatch_actions).unwrap();
        assert_eq!(
            world.get::<FullWidthMarker>(entity).unwrap().floating_frame,
            Some(frame)
        );
        assert!(world.get::<ResizeMarker>(entity).is_none());
        assert!(world.get::<RepositionMarker>(entity).is_none());
    }
}

#[test]
fn native_tabs_share_width_and_restore_after_focus_changes() {
    use crate::ecs::layout::WidthIntent;
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .single_mut(world)
        .unwrap()
        .convert_to_tab_group(first, second)
        .unwrap();
    for (operation, expected) in [
        (Operation::SetWidth(0.75), 0.75),
        (Operation::Maximize, 1.0),
        (Operation::Maximize, 0.75),
    ] {
        world.resource_mut::<Messages<Event>>().clear();
        world.write_message(Event::action_requested(Action::Window(operation)));
        world.run_system_once(dispatch_actions).unwrap();
        for member in [first, second] {
            assert_eq!(
                column_width(world, member),
                WidthIntent::ViewportRatio(expected)
            );
        }
        world.entity_mut(first).remove::<FocusedMarker>();
        world.entity_mut(second).insert(FocusedMarker);
    }
    assert_eq!(
        world.query::<&LayoutStrip>().single(world).unwrap().len(),
        1
    );
}

#[test]
fn maximize_checks_split_width_budget_before_changing_layout() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(5);
    let members = [0, 1, 2].map(|id| find_window_entity(id, harness.world()));
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .single_mut(world)
        .unwrap()
        .stack(members[1])
        .unwrap();
    set_column_width(world, members[0], f64::from(i32::MAX - 1024));
    set_column_width(world, members[2], 1.0);
    world.write_message(Event::action_requested(Action::Window(Operation::Maximize)));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.query::<&LayoutStrip>().single(world).unwrap().len(),
        2
    );
    assert_eq!(
        column_width(world, members[0]),
        crate::ecs::layout::WidthIntent::Absolute(f64::from(i32::MAX - 1024))
    );
    set_column_width(world, members[1], 400.0);
    world.resource_mut::<Messages<Event>>().clear();
    world.write_message(Event::action_requested(Action::Window(Operation::Maximize)));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.query::<&LayoutStrip>().single(world).unwrap().len(),
        3
    );
    assert_eq!(
        column_width(world, members[0]),
        crate::ecs::layout::WidthIntent::ViewportRatio(1.0)
    );
}

#[test]
fn resize_rejects_the_whole_column_if_a_sibling_frame_would_overflow() {
    use crate::ecs::{RepositionMarker, ResizeMarker};
    use crate::tests::{TestHarness, find_window_entity};
    for tabs in [false, true] {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(5);
        let first = find_window_entity(0, harness.world());
        let second = find_window_entity(1, harness.world());
        let world = harness.world();
        let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
        if tabs {
            strip.convert_to_tab_group(first, second).unwrap();
        } else {
            strip.stack(second).unwrap();
        }
        for (member, origin, size) in [
            (first, Origin::new(0, 20), Size::new(600, 300)),
            (second, Origin::new(i32::MAX - 100, 20), Size::new(100, 400)),
        ] {
            world.entity_mut(member).insert((
                RepositionMarker(origin),
                ResizeMarker(size),
                FullWidthMarker {
                    width_ratio: 0.5,
                    floating_frame: None,
                },
            ));
        }
        world.write_message(Event::action_requested(Action::Window(
            Operation::SetWidth(0.75),
        )));
        world.run_system_once(dispatch_actions).unwrap();
        assert_eq!(
            world.get::<ResizeMarker>(first).unwrap().0,
            Size::new(600, 300)
        );
        assert_eq!(
            world.get::<ResizeMarker>(second).unwrap().0,
            Size::new(100, 400)
        );
        assert_eq!(
            world.get::<RepositionMarker>(first).unwrap().0,
            Origin::new(0, 20)
        );
        for member in [first, second] {
            assert!(world.get::<FullWidthMarker>(member).is_some());
        }
    }
}

#[test]
fn snap_uses_pending_geometry_instead_of_the_previous_desired_frame() {
    use crate::ecs::{DesiredWindowFrame, RepositionMarker, ResizeMarker};
    use crate::tests::find_window_entity;
    let mut harness =
        floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
    let entity = find_window_entity(0, harness.world());
    let world = harness.world();
    world.entity_mut(entity).insert((
        DesiredWindowFrame(IRect::new(100, 100, 400, 300)),
        RepositionMarker(Origin::new(900, 100)),
        ResizeMarker(Size::new(600, 300)),
    ));
    world.write_message(Event::action_requested(Action::Window(Operation::Snap)));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.get::<RepositionMarker>(entity).unwrap().0,
        Origin::new(424, 100)
    );
    assert_eq!(
        world.get::<ResizeMarker>(entity).unwrap().0,
        Size::new(600, 300)
    );
}

#[test]
fn floating_resize_height_accumulates_on_pending_dimensions() {
    use crate::tests::find_window_entity;
    let mut harness =
        floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
    let entity = find_window_entity(0, harness.world());
    let viewport = harness
        .world()
        .run_system_once(|active: ActiveDisplay, config: Res<Config>| {
            active.viewport(&config).height()
        })
        .unwrap();
    let step = crate::util::round_px(
        harness.world().resource::<Config>().window_resize_step() * f64::from(viewport),
    );
    let world = harness.world();
    world
        .entity_mut(entity)
        .insert(crate::ecs::ResizeMarker(Size::new(600, 300)));
    world.write_message(Event::action_requested(Action::Window(Operation::Resize {
        axis: ResizeAxis::Height,
        direction: ResizeDirection::Grow,
    })));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.get::<crate::ecs::ResizeMarker>(entity).unwrap().0,
        Size::new(600, 300 + step)
    );
}

#[test]
fn tiled_height_commands_accumulate_raw_intent_without_native_geometry() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .single_mut(world)
        .unwrap()
        .stack(second)
        .unwrap();
    let viewport = world
        .run_system_once(|active: ActiveDisplay, config: Res<Config>| {
            active.viewport(&config).height()
        })
        .unwrap();
    world
        .entity_mut(first)
        .insert(crate::ecs::ResizeMarker(Size::new(600, 211)));
    let initial_height = world
        .query::<&LayoutStrip>()
        .single(world)
        .unwrap()
        .effective_stack_heights(0, Some(viewport))
        .unwrap()[0]
        .slot;
    for _ in 0..2 {
        admission::execute(
            world,
            Action::TargetedWindow {
                window_id: 0,
                operation: Operation::Resize {
                    axis: ResizeAxis::Height,
                    direction: ResizeDirection::Grow,
                },
            },
        )
        .unwrap();
    }
    let strip = world.query::<&LayoutStrip>().single(world).unwrap();
    let height = strip.effective_stack_heights(0, Some(viewport)).unwrap()[0].slot;
    assert_eq!(
        height,
        initial_height + 2 * 74,
        "two 74pt effective steps accumulate (750 * 0.10 rounds to 75, less one point of 200pt stack floor)"
    );
    assert_eq!(
        strip.height_state(first).unwrap().height_intent_revision(),
        2
    );
    assert_eq!(
        world.get::<crate::ecs::ResizeMarker>(first).unwrap().0,
        Size::new(600, 211)
    );
}

#[test]
fn resize_accepts_representable_frames_near_both_coordinate_limits() {
    use crate::tests::find_window_entity;
    for x in [i32::MIN + 100, i32::MAX - 700] {
        let mut harness =
            floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
        let entity = find_window_entity(0, harness.world());
        let frame = IRect::new(x, 100, x + 300, 300);
        harness.world().entity_mut(entity).insert((
            crate::ecs::Position(frame.min),
            Bounds(frame.size()),
            crate::ecs::ObservedWindowFrame(frame),
        ));
        harness
            .world()
            .write_message(Event::action_requested(Action::Window(Operation::Resize {
                axis: ResizeAxis::Height,
                direction: ResizeDirection::Grow,
            })));
        harness.world().run_system_once(dispatch_actions).unwrap();
        let origin = harness
            .world()
            .get::<crate::ecs::RepositionMarker>(entity)
            .unwrap()
            .0;
        let size = harness
            .world()
            .get::<crate::ecs::ResizeMarker>(entity)
            .unwrap()
            .0;
        assert_eq!(origin.x, if x < 0 { 0 } else { 724 });
        assert!(checked_window_frame(origin, size).is_some());
    }
}

#[test]
fn maximize_restore_rejects_invalid_or_overflowing_widths_without_losing_the_marker() {
    use crate::tests::{TestHarness, find_window_entity};
    for ratio in [
        0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::from(i32::MAX) / 1024.0,
    ] {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(5);
        let entity = find_window_entity(0, harness.world());
        harness.world().entity_mut(entity).insert(FullWidthMarker {
            width_ratio: ratio,
            floating_frame: None,
        });
        harness
            .world()
            .write_message(Event::action_requested(Action::Window(Operation::Maximize)));
        harness.world().run_system_once(dispatch_actions).unwrap();
        assert!(
            harness.world().get::<FullWidthMarker>(entity).is_some(),
            "ratio={ratio}"
        );
        assert!(
            harness
                .world()
                .get::<crate::ecs::ResizeMarker>(entity)
                .is_none()
        );
        assert!(
            harness
                .world()
                .get::<crate::ecs::RepositionMarker>(entity)
                .is_none()
        );
    }
}

#[test]
fn snap_rejects_an_unrepresentable_strip_translation() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(5);
    let entity = find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(crate::ecs::LayoutPosition(Origin::new(i32::MIN, 0)));
    let strip_entity = {
        let world = harness.world();
        world
            .query_filtered::<Entity, With<LayoutStrip>>()
            .single(world)
            .unwrap()
    };
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Snap)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    assert!(
        harness
            .world()
            .get::<crate::ecs::RepositionMarker>(strip_entity)
            .is_none()
    );
}
#[test]
fn rejected_stack_commands_preserve_restore_state_and_do_not_reshuffle() {
    use crate::tests::{TestHarness, find_window_entity};

    let mut harness = TestHarness::new().with_windows(3).with_focused_window(0);
    harness.pump_frames(5);
    let entity = find_window_entity(0, harness.world());
    harness.world().entity_mut(entity).insert(FullWidthMarker {
        width_ratio: 0.5,
        floating_frame: None,
    });
    let before = {
        let world = harness.world();
        world
            .query::<&LayoutStrip>()
            .single(world)
            .unwrap()
            .columns()
            .map(|column| (column.len(), column.window_iter().collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    };
    let strip_entity = {
        let world = harness.world();
        world
            .query_filtered::<Entity, With<LayoutStrip>>()
            .single(world)
            .unwrap()
    };
    harness.world().clear_trackers();
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(
            Operation::ToggleStack,
        )));
    harness.world().run_system_once(dispatch_actions).unwrap();
    assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
    assert!(
        harness
            .world()
            .get::<crate::ecs::ReshuffleAroundMarker>(entity)
            .is_none()
    );
    assert!(
        !harness
            .world()
            .entity(strip_entity)
            .get_ref::<LayoutStrip>()
            .unwrap()
            .is_changed()
    );
    let world = harness.world();
    assert_eq!(
        world
            .query::<&LayoutStrip>()
            .single(world)
            .unwrap()
            .columns()
            .map(|column| (column.len(), column.window_iter().collect::<Vec<_>>()))
            .collect::<Vec<_>>(),
        before
    );
}

#[test]
fn rejected_tiled_height_resize_preserves_maximize_restore_state() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(5);
    let entity = find_window_entity(0, harness.world());
    harness.world().entity_mut(entity).insert(FullWidthMarker {
        width_ratio: 0.5,
        floating_frame: None,
    });
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Resize {
            axis: ResizeAxis::Height,
            direction: ResizeDirection::Grow,
        })));
    harness.world().run_system_once(dispatch_actions).unwrap();
    assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
    assert!(
        harness
            .world()
            .get::<crate::ecs::ResizeMarker>(entity)
            .is_none()
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::ReshuffleAroundMarker>(entity)
            .is_none()
    );
}

#[test]
fn rejected_balance_width_budget_preserves_every_column_and_restore_marker() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(5);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    for &entity in &entities {
        harness.world().entity_mut(entity).insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: None,
        });
    }
    harness
        .world()
        .entity_mut(entities[0])
        .insert(Bounds(Size::new(i32::MAX / 2, 500)));
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Balance)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    for entity in entities {
        assert!(
            harness
                .world()
                .get::<crate::ecs::ResizeMarker>(entity)
                .is_none()
        );
        assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
        assert!(
            harness
                .world()
                .get::<crate::ecs::ReshuffleAroundMarker>(entity)
                .is_none()
        );
    }
}

#[test]
fn equalize_keeps_previously_queued_column_widths() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let entities = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .single_mut(world)
        .unwrap()
        .stack(entities[1])
        .unwrap();
    for &entity in &entities {
        harness
            .world()
            .entity_mut(entity)
            .insert(crate::ecs::ResizeMarker(Size::new(600, 300)));
    }
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Equalize)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    for entity in entities {
        assert_eq!(
            harness
                .world()
                .get::<crate::ecs::ResizeMarker>(entity)
                .unwrap()
                .0
                .x,
            600
        );
    }
}

#[test]
fn balance_preserves_pending_heights_and_uses_the_pending_focused_width() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(5);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    for (index, &entity) in entities.iter().enumerate() {
        harness
            .world()
            .entity_mut(entity)
            .insert(crate::ecs::ResizeMarker(Size::new(
                if index == 0 { 600 } else { 400 },
                250 + i32::try_from(index).unwrap(),
            )));
    }
    set_column_width(harness.world(), entities[0], 600.0);
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Balance)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    for (index, entity) in entities.into_iter().enumerate() {
        assert_eq!(
            column_width(harness.world(), entity),
            crate::ecs::layout::WidthIntent::Absolute(600.0)
        );
        assert_eq!(
            harness
                .world()
                .get::<crate::ecs::ResizeMarker>(entity)
                .unwrap()
                .0,
            Size::new(
                if index == 0 { 600 } else { 400 },
                250 + i32::try_from(index).unwrap()
            )
        );
    }
}

#[test]
fn balance_rejects_one_unrepresentable_member_without_partial_updates() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(5);
    let first = find_window_entity(0, harness.world());
    let second = find_window_entity(1, harness.world());
    harness.world().entity_mut(second).insert((
        crate::ecs::RepositionMarker(Origin::new(i32::MAX - 100, 20)),
        crate::ecs::ResizeMarker(Size::new(100, 200)),
    ));
    for entity in [first, second] {
        harness.world().entity_mut(entity).insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: None,
        });
    }
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Balance)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    assert!(
        harness
            .world()
            .get::<crate::ecs::ResizeMarker>(first)
            .is_none()
    );
    assert_eq!(
        harness
            .world()
            .get::<crate::ecs::ResizeMarker>(second)
            .unwrap()
            .0,
        Size::new(100, 200)
    );
    for entity in [first, second] {
        assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
    }
}

#[test]
fn balance_accepts_the_largest_uniform_width_that_fits_the_strip() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(5);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    let width = i32::MAX / 3;
    set_column_width(harness.world(), entities[0], f64::from(width));
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Balance)));
    harness.world().run_system_once(dispatch_actions).unwrap();
    for entity in entities {
        assert_eq!(
            column_width(harness.world(), entity),
            crate::ecs::layout::WidthIntent::Absolute(f64::from(width))
        );
    }
}

#[test]
fn stack_toggle_rejects_overflow_then_recovers_without_losing_restore_state() {
    use crate::tests::{TestHarness, find_window_entity};
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(1);
    harness.pump_frames(5);
    let members = [
        find_window_entity(0, harness.world()),
        find_window_entity(1, harness.world()),
    ];
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .single_mut(world)
        .unwrap()
        .stack(members[1])
        .unwrap();
    set_column_width(harness.world(), members[0], f64::from(i32::MAX / 2));
    harness
        .world()
        .entity_mut(members[1])
        .insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: None,
        });
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(
            Operation::ToggleStack,
        )));
    harness.world().run_system_once(dispatch_actions).unwrap();
    let world = harness.world();
    assert_eq!(
        world.query::<&LayoutStrip>().single(world).unwrap().len(),
        2
    );
    assert!(world.get::<FullWidthMarker>(members[1]).is_some());
    assert!(
        world
            .get::<crate::ecs::ReshuffleAroundMarker>(members[1])
            .is_none()
    );
    set_column_width(world, members[0], 400.0);
    world.resource_mut::<Messages<Event>>().clear();
    world.write_message(Event::action_requested(Action::Window(
        Operation::ToggleStack,
    )));
    world.run_system_once(dispatch_actions).unwrap();
    assert_eq!(
        world.query::<&LayoutStrip>().single(world).unwrap().len(),
        3
    );
    assert!(world.get::<FullWidthMarker>(members[1]).is_none());
    assert!(
        world
            .get::<crate::ecs::ReshuffleAroundMarker>(members[1])
            .is_some()
    );
    harness.pump_frames(5);
}

#[test]
fn equalize_ignores_unavailable_or_unrepresentable_native_geometry() {
    use crate::tests::{TestHarness, find_window_entity};
    for unavailable in [false, true] {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(5);
        let first = find_window_entity(0, harness.world());
        let second = find_window_entity(1, harness.world());
        let world = harness.world();
        world
            .query::<&mut LayoutStrip>()
            .single_mut(world)
            .unwrap()
            .stack(second)
            .unwrap();
        world
            .query::<&mut LayoutStrip>()
            .single_mut(world)
            .unwrap()
            .set_height_weight(first, 3.0)
            .unwrap();
        world
            .entity_mut(first)
            .insert(crate::ecs::ResizeMarker(Size::new(600, 300)));
        world.entity_mut(second).insert((
            crate::ecs::RepositionMarker(Origin::new(0, i32::MAX - 300)),
            crate::ecs::ResizeMarker(Size::new(600, 100)),
        ));
        if unavailable {
            world.entity_mut(second).remove::<Bounds>();
        }
        world.write_message(Event::action_requested(Action::Window(Operation::Equalize)));
        world.run_system_once(dispatch_actions).unwrap();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        assert_eq!(
            strip.height_state(first).unwrap().weight().to_bits(),
            1.0_f64.to_bits()
        );
        assert_eq!(
            strip.height_state(second).unwrap().weight().to_bits(),
            1.0_f64.to_bits()
        );
        assert_eq!(
            world.get::<crate::ecs::ResizeMarker>(first).unwrap().0,
            Size::new(600, 300)
        );
        assert_eq!(
            world.get::<crate::ecs::ResizeMarker>(second).unwrap().0,
            Size::new(600, 100)
        );
    }
}

fn floating_geometry_harness(
    options: crate::config::MainOptions,
    display: IRect,
) -> crate::tests::TestHarness {
    use crate::config::WindowParams;
    use crate::tests::{TEST_DISPLAY_ID, TEST_WORKSPACE_ID, TestHarness};

    let mut floating = WindowParams::new(".*", None);
    floating.floating = Some(true);
    let mut harness = TestHarness::new()
        .with_config((options, vec![floating]).into())
        .with_display(TEST_DISPLAY_ID, display, vec![TEST_WORKSPACE_ID])
        .with_window(0, |window| {
            window.frame = IRect::from_corners(
                display.min + IVec2::new(100, 100),
                display.min + IVec2::new(400, 300),
            );
        })
        .with_focused_window(0);
    harness.pump_frames(5);
    harness
}

#[test]
fn floating_resize_large_step_clamps_without_overflow() {
    for (axis, direction, expected) in [
        (
            ResizeAxis::Width,
            ResizeDirection::Grow,
            IVec2::new(1024, 200),
        ),
        (
            ResizeAxis::Height,
            ResizeDirection::Grow,
            IVec2::new(300, 748),
        ),
        (
            ResizeAxis::Width,
            ResizeDirection::Shrink,
            IVec2::new(100, 200),
        ),
        (
            ResizeAxis::Height,
            ResizeDirection::Shrink,
            IVec2::new(300, 100),
        ),
    ] {
        let options = crate::config::MainOptions {
            window_resize_step: Some(0.1),
            ..Default::default()
        };
        let mut harness = floating_geometry_harness(options, IRect::new(0, 0, 1024, 768));
        for _ in 0..200 {
            harness
                .world()
                .write_message(crate::events::Event::ActionRequested {
                    action: Action::Window(Operation::Resize { axis, direction }),
                });
            harness.pump_frames(1);
        }
        assert_eq!(
            harness.mock_state.actual_window_frame(0).unwrap().size(),
            expected,
            "{axis:?} {direction:?} must clamp at the viewport edge"
        );
    }
}

#[test]
fn floating_resize_respects_native_minimum_and_maximum() {
    use crate::manager::{WindowSizeRange, WindowSizeRangeObservation};

    for (range, start_width, direction, expected) in [
        (
            WindowSizeRange {
                min: Size::new(500, 0),
                max: Size::new(800, i32::MAX),
            },
            600,
            ResizeDirection::Shrink,
            IVec2::new(500, 200),
        ),
        (
            WindowSizeRange {
                min: Size::new(0, 0),
                max: Size::new(390, i32::MAX),
            },
            300,
            ResizeDirection::Grow,
            IVec2::new(390, 200),
        ),
    ] {
        let mut harness =
            floating_geometry_harness(MainOptions::default(), IRect::new(0, 0, 1024, 768));
        harness.mock_state.update_window(0, |window| {
            window.frame = IRect::new(100, 100, 100 + start_width, 300);
            window.native_size_range = Some(WindowSizeRangeObservation::Bounded(range));
        });
        harness.pump_frames(30);
        for _ in 0..20 {
            harness
                .world()
                .write_message(crate::events::Event::ActionRequested {
                    action: Action::Window(Operation::Resize {
                        axis: ResizeAxis::Width,
                        direction,
                    }),
                });
            harness.pump_frames(1);
        }
        assert_eq!(
            harness.mock_state.actual_window_frame(0).unwrap().size(),
            expected,
            "native range {range:?} must constrain floating {direction:?}"
        );
    }
}

#[test]
fn floating_grow_above_the_viewport_is_a_noop() {
    use crate::commands::{floating_resize_frame, resize_step_points};

    let frame = IRect::new(100, 100, 1300, 300);
    let viewport = IRect::new(0, 0, 1024, 768);
    assert_eq!(
        floating_resize_frame(
            &Operation::Resize {
                axis: ResizeAxis::Width,
                direction: ResizeDirection::Grow,
            },
            frame,
            viewport,
            &Config::default(),
            None,
        ),
        None,
        "grow above 100% is a no-op, not a smaller target"
    );
    assert_eq!(resize_step_points(viewport.width(), 0.1), Some(102));
}

#[test]
fn floating_cycle_uses_presets_and_native_limits() {
    use crate::manager::{WindowSizeRange, WindowSizeRangeObservation};

    let options = crate::config::MainOptions {
        window_width_presets: vec![0.25, 0.5, 0.75, 1.5],
        ..Default::default()
    };
    let mut harness = floating_geometry_harness(options, IRect::new(0, 0, 1024, 768));
    harness.mock_state.update_window(0, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Bounded(WindowSizeRange {
            min: Size::new(0, 0),
            max: Size::new(600, i32::MAX),
        }));
    });
    harness.pump_frames(30);
    for expected in [512, 600] {
        harness
            .world()
            .write_message(crate::events::Event::ActionRequested {
                action: Action::Window(Operation::CycleWidth),
            });
        harness.pump_frames(5);
        assert_eq!(
            harness.mock_state.actual_window_frame(0).unwrap().width(),
            expected
        );
    }
}

#[test]
fn floating_move_large_step_clamps_on_positive_and_negative_displays() {
    for display_origin in [IVec2::ZERO, IVec2::new(-1024, -768)] {
        for (direction, offset) in [
            (Direction::West, IVec2::new(0, 100)),
            (Direction::East, IVec2::new(724, 100)),
            (Direction::North, IVec2::new(100, 20)),
            (Direction::South, IVec2::new(100, 568)),
        ] {
            let options = crate::config::MainOptions {
                floating_window_move_step: Some(i32::MAX),
                ..Default::default()
            };
            let display =
                IRect::from_corners(display_origin, display_origin + IVec2::new(1024, 768));
            let mut harness = floating_geometry_harness(options, display);
            harness
                .world()
                .write_message(crate::events::Event::ActionRequested {
                    action: Action::Window(Operation::Move(direction.clone())),
                });
            harness.pump_frames(5);
            let frame = harness.mock_state.actual_window_frame(0).unwrap();
            assert_eq!(frame.min, display_origin + offset, "{direction:?}");
            assert_eq!(frame.size(), IVec2::new(300, 200));
        }
    }
}

#[test]
fn floating_geometry_commands_preserve_state_without_a_usable_viewport() {
    for (right, bottom) in [(1024, 0), (1025, 0), (0, 748), (0, 749)] {
        for operation in [
            Operation::Move(Direction::East),
            Operation::Center,
            Operation::Maximize,
            Operation::Resize {
                axis: ResizeAxis::Width,
                direction: ResizeDirection::Grow,
            },
            Operation::Resize {
                axis: ResizeAxis::Height,
                direction: ResizeDirection::Shrink,
            },
            Operation::SetWidth(0.5),
        ] {
            let options = crate::config::MainOptions {
                padding_right: Some(right),
                padding_bottom: Some(bottom),
                ..Default::default()
            };
            let mut harness = floating_geometry_harness(options, IRect::new(0, 0, 1024, 768));
            let before = harness.mock_state.actual_window_frame(0).unwrap();
            let writes = harness.mock_state.frame_write_attempts(0);
            let entity = crate::tests::find_window_entity(0, harness.world());
            harness.world().entity_mut(entity).insert(FullWidthMarker {
                width_ratio: 0.5,
                floating_frame: Some(before),
            });
            harness
                .world()
                .write_message(crate::events::Event::ActionRequested {
                    action: Action::Window(operation.clone()),
                });
            harness.pump_frames(5);
            assert_eq!(
                harness.mock_state.actual_window_frame(0),
                Some(before),
                "{operation:?}"
            );
            assert_eq!(
                harness.mock_state.frame_write_attempts(0),
                writes,
                "{operation:?}"
            );
            assert!(
                harness.world().get::<FullWidthMarker>(entity).is_some(),
                "{operation:?}"
            );
        }
    }
}

#[test]
fn unrepresentable_column_width_preserves_frames_and_maximize_state() {
    use crate::tests::{TestHarness, find_window_entity};

    let ratio = f64::from(i32::MAX) / 1024.0;
    for operation in [
        Operation::SetWidth(ratio),
        Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow,
        },
    ] {
        let options = crate::config::MainOptions {
            window_resize_step: Some(f64::from(i32::MAX)),
            window_width_presets: vec![1.0],
            ..Default::default()
        };
        let mut harness = TestHarness::new()
            .with_config((options, vec![]).into())
            .with_windows(3);
        harness.pump_frames(5);
        let entity = find_window_entity(0, harness.world());
        let frame = harness.mock_state.actual_window_frame(0).unwrap();
        let writes = harness.mock_state.frame_write_attempts(0);
        harness.world().entity_mut(entity).insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: None,
        });
        harness
            .world()
            .write_message(crate::events::Event::action_requested(Action::Window(
                operation.clone(),
            )));
        harness.pump_frames(5);
        if matches!(operation, Operation::SetWidth(_)) {
            assert_eq!(harness.mock_state.actual_window_frame(0), Some(frame));
            assert_eq!(harness.mock_state.frame_write_attempts(0), writes);
            assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
        } else {
            assert_eq!(
                harness.mock_state.actual_window_frame(0).unwrap().width(),
                super::TEST_DISPLAY_WIDTH,
                "a large step clamps at 100% instead of being unrepresentable"
            );
        }
    }
}

#[test]
fn invalid_width_ratio_preserves_floating_geometry_and_maximize_state() {
    for ratio in [
        0.0,
        -1.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MIN_POSITIVE,
        f64::MAX,
    ] {
        let mut harness = floating_geometry_harness(
            crate::config::MainOptions::default(),
            IRect::new(0, 0, 1024, 768),
        );
        let before = harness.mock_state.actual_window_frame(0).unwrap();
        let writes = harness.mock_state.frame_write_attempts(0);
        let entity = crate::tests::find_window_entity(0, harness.world());
        harness.world().entity_mut(entity).insert(FullWidthMarker {
            width_ratio: 0.5,
            floating_frame: Some(before),
        });
        harness
            .world()
            .write_message(crate::events::Event::ActionRequested {
                action: Action::Window(Operation::SetWidth(ratio)),
            });
        harness.pump_frames(5);
        assert_eq!(
            harness.mock_state.actual_window_frame(0),
            Some(before),
            "{ratio}"
        );
        assert_eq!(
            harness.mock_state.frame_write_attempts(0),
            writes,
            "{ratio}"
        );
        assert!(harness.world().get::<FullWidthMarker>(entity).is_some());
    }
}

#[test]
fn system_overview_actions_reach_the_platform_once_per_request_even_after_failure() {
    use crate::manager::MockWindowManagerApi;
    use crate::platform::mission_control::SystemOverview;
    use std::sync::{Arc, Mutex};

    let received = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&received);
    let mut manager = MockWindowManagerApi::new();
    manager
        .expect_perform_system_overview()
        .times(3)
        .returning(move |overview| {
            recorded.lock().unwrap().push(overview);
            if overview == SystemOverview::ShowDesktop {
                Err(crate::errors::Error::Generic(
                    "mock launch failure".to_owned(),
                ))
            } else {
                Ok(())
            }
        });
    let mut app = App::new();
    app.add_message::<Event>()
        .init_resource::<crate::lifecycle::Lifecycle>()
        .insert_resource(WindowManager(Box::new(manager)))
        .add_systems(PreUpdate, dispatch_actions);
    for action in [
        Action::MissionControl,
        Action::ShowDesktop,
        Action::MissionControl,
    ] {
        app.world_mut()
            .write_message(Event::ActionRequested { action });
    }
    app.world_mut().write_message(Event::MissionControlExit);
    app.update();
    app.update();
    assert_eq!(
        *received.lock().unwrap(),
        vec![
            SystemOverview::MissionControl,
            SystemOverview::ShowDesktop,
            SystemOverview::MissionControl,
        ]
    );
}

#[test]
fn checked_lifecycle_actions_start_stopping_without_running_the_effect() {
    for action in [Action::Quit, Action::Restart] {
        let mut world = World::new();
        world.init_resource::<crate::lifecycle::Lifecycle>();
        assert!(admission::execute(&mut world, action).is_ok());
        assert_eq!(
            world.resource::<crate::lifecycle::Lifecycle>().phase(),
            crate::lifecycle::Phase::Stopping
        );
    }
}

fn setup_world_with_layout() -> (World, LayoutStrip, Vec<Entity>) {
    let mut world = World::new();
    // e0, e1 are stacked, e2 is single, e3 is single
    let entities = world
        .spawn_batch(vec![(), (), (), ()])
        .collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    strip.append(entities[0]); // This will become a stack
    strip.append(entities[1]);
    strip.append(entities[2]);
    strip.append(entities[3]);
    strip.stack(entities[1]).unwrap(); // Stack e1 onto e0

    (world, strip, entities)
}

#[test]
fn test_get_window_in_direction_simple() {
    let (_world, strip, entities) = setup_world_with_layout();
    let e0 = entities[0];
    let e2 = entities[2];
    let e3 = entities[3];
    let east = Direction::East;
    let west = Direction::West;

    // From e2, east should be e3, west should be e0 (top of stack)
    assert_eq!(get_window_in_direction(&east, e2, &strip, None), Some(e3));
    assert_eq!(get_window_in_direction(&west, e2, &strip, None), Some(e0));

    // From e3, west is e2, east is None
    assert_eq!(get_window_in_direction(&west, e3, &strip, None), Some(e2));
    assert_eq!(get_window_in_direction(&east, e3, &strip, None), None);

    // From e0, east is e2, west is None
    assert_eq!(get_window_in_direction(&east, e0, &strip, None), Some(e2));
    assert_eq!(get_window_in_direction(&west, e0, &strip, None), None);
}

#[test]
fn test_get_window_in_direction_stacked() {
    let (_world, strip, entities) = setup_world_with_layout();
    let e0 = entities[0];
    let e1 = entities[1];
    let north = Direction::North;
    let south = Direction::South;

    // From e0 (top of stack), south should be e1, north is None
    assert_eq!(get_window_in_direction(&south, e0, &strip, None), Some(e1));
    assert_eq!(get_window_in_direction(&north, e0, &strip, None), None);

    // From e1 (bottom of stack), north should be e0, south is None
    assert_eq!(get_window_in_direction(&north, e1, &strip, None), Some(e0));
    assert_eq!(get_window_in_direction(&south, e1, &strip, None), None);
}

#[test]
fn test_get_window_in_direction_adjacent_stacks() {
    // Layout: [Stack(e0, e1), Stack(e2, e3)]
    let mut world = World::new();
    let entities = world
        .spawn_batch(vec![(), (), (), ()])
        .collect::<Vec<Entity>>();

    let mut strip = LayoutStrip::default();
    strip.append(entities[0]);
    strip.append(entities[1]);
    strip.append(entities[2]);
    strip.append(entities[3]);
    strip.stack(entities[1]).unwrap(); // Stack e1 onto e0: [Stack(e0, e1), e2, e3]
    strip.stack(entities[3]).unwrap(); // Stack e3 onto e2: [Stack(e0, e1), Stack(e2, e3)]

    let east = Direction::East;
    let west = Direction::West;

    // From e0 (top-left), east should go to e2 (top-right)
    assert_eq!(
        get_window_in_direction(&east, entities[0], &strip, None),
        Some(entities[2])
    );
    // From e1 (bottom-left), east should go to e3 (bottom-right)
    assert_eq!(
        get_window_in_direction(&east, entities[1], &strip, None),
        Some(entities[3])
    );
    // From e2 (top-right), west should go to e0 (top-left)
    assert_eq!(
        get_window_in_direction(&west, entities[2], &strip, None),
        Some(entities[0])
    );
    // From e3 (bottom-right), west should go to e1 (bottom-left)
    assert_eq!(
        get_window_in_direction(&west, entities[3], &strip, None),
        Some(entities[1])
    );
}

#[test]
fn pick_nearest_in_direction_east_picks_closer() {
    let mut world = World::new();
    let near = world.spawn(()).id();
    let far = world.spawn(()).id();
    let focused = bevy::math::IVec2::new(0, 0);
    let candidates = vec![
        (near, bevy::math::IVec2::new(10, 0)),
        (far, bevy::math::IVec2::new(50, 0)),
    ];
    assert_eq!(
        pick_nearest_in_direction(&Direction::East, focused, candidates),
        Some(near),
    );
}

#[test]
fn pick_nearest_in_direction_respects_cone() {
    let mut world = World::new();
    let candidate = world.spawn(()).id();
    let focused = bevy::math::IVec2::new(0, 0);
    // y/x ratio > 1 → outside the 45° east cone.
    let candidates = vec![(candidate, bevy::math::IVec2::new(10, 20))];
    assert_eq!(
        pick_nearest_in_direction(&Direction::East, focused, candidates),
        None,
    );
}

#[test]
fn pick_nearest_in_direction_ignores_wrong_side() {
    let mut world = World::new();
    let west_one = world.spawn(()).id();
    let focused = bevy::math::IVec2::new(0, 0);
    let candidates = vec![(west_one, bevy::math::IVec2::new(-10, 0))];
    assert_eq!(
        pick_nearest_in_direction(&Direction::East, focused, candidates),
        None,
    );
}

#[test]
fn pick_nearest_in_direction_first_last_return_none() {
    let mut world = World::new();
    let any = world.spawn(()).id();
    let focused = bevy::math::IVec2::new(0, 0);
    let candidates = vec![(any, bevy::math::IVec2::new(10, 0))];
    assert_eq!(
        pick_nearest_in_direction(&Direction::First, focused, candidates.clone()),
        None,
    );
    assert_eq!(
        pick_nearest_in_direction(&Direction::Last, focused, candidates),
        None,
    );
}

// ---- AC-2 / AC-9: the representative read through the navigation surface.
// Deliberate divergence: the tab group's memory is `[a, b]` while the
// confirmed focus is `b`. Every reader below must answer `b`; the old
// `top()`/`StackItem::top()` answered `a`.

fn adjacent_tab_strip() -> (World, LayoutStrip, Entity, Entity, Entity) {
    let mut world = World::new();
    let x = world.spawn_empty().id();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(x);
    strip.append(a);
    strip.append(b);
    strip.append_tab_group(&[a, b]);
    (world, strip, x, a, b)
}

fn stacked_tab_strip() -> (World, LayoutStrip, Entity, Entity, Entity) {
    use crate::ecs::layout::WindowItem;
    let mut world = World::new();
    let y = world.spawn_empty().id();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::single(y),
        WindowItem::group(&[a, b]).unwrap(),
    ]));
    (world, strip, y, a, b)
}

#[test]
fn representative_family_reads_the_confirmed_tab() {
    use crate::commands::admission::Admission;
    let (_world, strip, x, a, b) = adjacent_tab_strip();
    let column = strip.get(1).unwrap();
    assert_eq!(column.representative(Some(b)), Some(b));
    assert_eq!(column.representative_at_or_last(0, Some(b)), Some(b));
    assert_eq!(
        strip.all_columns(Some(b)),
        vec![strip.get(0).unwrap().representative(Some(b)).unwrap(), b]
    );
    assert_eq!(Admission::column_leader(&strip, 1, Some(b)).unwrap(), b);
    // AC-9(a): East from the left column lands on the confirmed member.
    assert_eq!(
        get_window_in_direction(&Direction::East, x, &strip, Some(b)),
        Some(b),
        "east must answer the confirmed member, not the memory"
    );
    // AC-9(d): Nth on the current column answers the confirmed member.
    assert_eq!(
        get_window_in_direction(&Direction::Nth(1), x, &strip, Some(b)),
        Some(b),
    );
    // AC-9(e): a focus outside the target column keeps the old answer.
    assert_eq!(
        entry_focus_target(&Direction::Last, &strip, Some(x)),
        Some(a),
        "a focus outside the target column answers the memory as before"
    );
}

#[test]
fn entry_focus_target_first_and_east_enter_from_the_first_column() {
    // `[NativeTabs([a, b]), Single(x)]`: First and East enter the strip from the
    // first column, and a focus sitting in the other column is outside that
    // entry target, so they answer the remembered member — bit for bit what
    // they answered before the focus-aware resolver.
    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let x = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append(a);
    strip.append(b);
    strip.append(x);
    strip.append_tab_group(&[a, b]);
    assert_eq!(strip.len(), 2);
    assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![a, b]]);

    assert_eq!(
        entry_focus_target(&Direction::First, &strip, Some(x)),
        Some(a),
        "First enters the strip from the first column's memory"
    );
    assert_eq!(
        entry_focus_target(&Direction::East, &strip, Some(x)),
        Some(a),
        "East enters the strip from the first column's memory"
    );
    assert_eq!(
        entry_focus_target(&Direction::Nth(0), &strip, Some(x)),
        Some(a),
    );
    // A focus inside the entry target follows the confirmed member instead.
    assert_eq!(
        entry_focus_target(&Direction::First, &strip, Some(b)),
        Some(b),
    );
    // West/Last enters from the last column, which holds the focus here.
    assert_eq!(
        entry_focus_target(&Direction::Last, &strip, Some(x)),
        Some(x)
    );
}

#[test]
fn stack_item_representative_biases_within_the_addressed_item() {
    let (mut world, strip, y, a, b) = stacked_tab_strip();
    // AC-9(b): focus outside the item answers the memory.
    let outside = world.spawn_empty().id();
    assert_eq!(
        get_window_in_direction(&Direction::South, y, &strip, Some(outside)),
        Some(a)
    );
    // AC-9(c): focus inside the item answers the focused member.
    assert_eq!(
        get_window_in_direction(&Direction::South, y, &strip, Some(b)),
        Some(b),
        "item-level bias must follow the confirmed member"
    );
}

#[test]
fn stack_first_item_bias_and_north_direction() {
    use crate::ecs::layout::WindowItem;
    let mut world = World::new();
    let y = world.spawn_empty().id();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::group(&[a, b]).unwrap(),
        WindowItem::single(y),
    ]));
    let column = strip.get(0).unwrap();
    // Column identity: focus inside the first item biases it.
    assert_eq!(column.representative(Some(b)), Some(b));
    // Focus in a later item does not move the column identity.
    assert_eq!(column.representative(Some(y)), Some(a));
    // North from the lower item lands on the first item's representative.
    assert_eq!(
        get_window_in_direction(&Direction::North, y, &strip, Some(b)),
        Some(b)
    );
}

#[test]
fn remembered_tabs_selection_resolves_every_horizontal_and_absolute_direction() {
    let mut world = World::new();
    let entities = world.spawn_batch(vec![(); 6]).collect::<Vec<Entity>>();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::single(entities[0]),
        WindowItem::single(entities[1]),
    ]));
    strip.append(entities[2]);
    strip.append_column(Column::of_items(vec![
        WindowItem::single(entities[3]),
        WindowItem::single(entities[4]),
    ]));
    let strip_entity = world.spawn_empty().id();
    let first_column = strip.column_id(entities[0]).unwrap();
    let last_column = strip.column_id(entities[3]).unwrap();
    let first_remembered = strip.height_state(entities[1]).unwrap().id();
    let last_remembered = strip.height_state(entities[4]).unwrap().id();
    let mut selection = TabsSelectionState::default();
    selection.set(strip_entity, first_column, first_remembered);
    selection.set(strip_entity, last_column, last_remembered);

    for (direction, expected) in [
        (Direction::East, entities[4]),
        (Direction::West, entities[1]),
        (Direction::First, entities[1]),
        (Direction::Last, entities[4]),
        (Direction::Nth(0), entities[1]),
        (Direction::Nth(2), entities[4]),
    ] {
        assert_eq!(
            get_window_in_direction_with_tabs_selection(
                &direction,
                entities[2],
                strip_entity,
                &strip,
                None,
                Some(&selection),
            ),
            Some(expected),
            "{direction:?} must use the target column's remembered item"
        );
    }

    for (direction, expected) in [
        (Direction::East, entities[1]),
        (Direction::First, entities[1]),
        (Direction::West, entities[4]),
        (Direction::Last, entities[4]),
        (Direction::Nth(2), entities[4]),
    ] {
        assert_eq!(
            entry_focus_target_with_tabs_selection(
                &direction,
                strip_entity,
                &strip,
                None,
                Some(&selection),
            ),
            Some(expected),
            "entry via {direction:?} must use the target column's remembered item"
        );
    }

    // Invalid remembered identities are ignored rather than becoming a target.
    selection.set(
        strip_entity,
        first_column,
        crate::ecs::layout::StackItemId(999_999),
    );
    assert_eq!(
        get_window_in_direction_with_tabs_selection(
            &Direction::West,
            entities[2],
            strip_entity,
            &strip,
            None,
            Some(&selection),
        ),
        Some(entities[0])
    );
}

#[test]
fn tabs_selection_does_not_override_north_or_south_item_navigation() {
    let mut world = World::new();
    let first = world.spawn_empty().id();
    let second = world.spawn_empty().id();
    let mut strip = LayoutStrip::default();
    strip.append_column(Column::of_items(vec![
        WindowItem::single(first),
        WindowItem::single(second),
    ]));
    let strip_entity = world.spawn_empty().id();
    let column = strip.column_id(first).unwrap();
    let mut selection = TabsSelectionState::default();
    selection.set(
        strip_entity,
        column,
        strip.height_state(first).unwrap().id(),
    );

    assert_eq!(
        get_window_in_direction_with_tabs_selection(
            &Direction::South,
            first,
            strip_entity,
            &strip,
            None,
            Some(&selection),
        ),
        Some(second),
        "South moves to the next item even when the first item is remembered"
    );
    assert_eq!(
        get_window_in_direction_with_tabs_selection(
            &Direction::North,
            second,
            strip_entity,
            &strip,
            None,
            Some(&selection),
        ),
        Some(first)
    );
}

/// A window opened while Spool runs must answer a width edit immediately.
///
/// The reported symptom: `alt+minus` / `alt+equal` do nothing on a freshly opened
/// window, and start working after focus leaves it and comes back. The width edit
/// itself is state-only (the module that owns it says so), so the newcomer has to
/// be the command target before the platform has answered (ADR 0056).
///
/// The reported symptom: `alt+minus` / `alt+equal` do nothing on a freshly opened
/// window, and start working after focus leaves it and comes back. The width edit
/// itself is state-only (the module that owns it says so), so the newcomer has to
/// be the command target before the platform has answered (ADR 0056).
#[test]
fn a_window_opened_while_spool_runs_can_be_grown_immediately() {
    use crate::tests::{
        TEST_PROCESS_ID, TEST_WINDOW_HEIGHT, TEST_WINDOW_WIDTH, TEST_WORKSPACE_ID, TestHarness,
        find_window_entity,
    };

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);

    drop(harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        2,
        IRect::new(
            1400,
            100,
            1400 + TEST_WINDOW_WIDTH,
            100 + TEST_WINDOW_HEIGHT,
        ),
    ));
    harness.pump_frames(10);

    let entity = find_window_entity(2, harness.world());

    let column_width = |world: &mut World| {
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        let index = strip.index_of(entity).unwrap();
        strip.effective_column_width(index).unwrap().slot
    };
    let before = column_width(harness.world());

    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow,
        })));
    harness.pump_frames(2);

    let after = column_width(harness.world());
    eprintln!(
        "DIAG width {before} -> {after}; frame={:?}",
        harness.mock_state.actual_window_frame(2)
    );
    assert!(
        after > before,
        "a width edit on a freshly opened window must be accepted: {before} -> {after}"
    );
}

/// The other half of ADR 0056: when the application has already made its new
/// window key, the arrival confirms through the ordinary observation and submits
/// nothing. Re-asking an application that already agrees is the redundant native
/// focus write that ADR 0055 exists to remove.
#[test]
fn an_arrival_the_platform_already_answered_submits_no_focus() {
    use crate::tests::{
        TEST_PROCESS_ID, TEST_WINDOW_HEIGHT, TEST_WINDOW_WIDTH, TEST_WORKSPACE_ID, TestHarness,
        find_window_entity,
    };

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    let writes_before = harness.mock_state.focus_write_attempts();

    drop(harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        2,
        IRect::new(
            1400,
            100,
            1400 + TEST_WINDOW_WIDTH,
            100 + TEST_WINDOW_HEIGHT,
        ),
    ));
    // The application made its new window key, which is what a frontmost
    // application does before Spool can discover the window.
    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.focused_window_id = Some(2));
    harness.pump_frames(10);

    let entity = find_window_entity(2, harness.world());
    assert!(
        harness.world().get::<FocusedMarker>(entity).is_some(),
        "the platform's own answer confirms the arrival"
    );
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity(),
        None,
        "an arrival the platform already answered needs no request"
    );
    assert_eq!(
        harness.mock_state.focus_write_attempts(),
        writes_before,
        "the arrival must not re-ask an application that already shows this window as key"
    );
}

/// An arrival in an application that is not frontmost carries no focus intent:
/// the front-switch path owns focus when that application comes forward.
#[test]
fn an_arrival_in_a_background_application_requests_no_focus() {
    use crate::tests::{
        TEST_PROCESS_ID, TEST_WINDOW_HEIGHT, TEST_WINDOW_WIDTH, TEST_WORKSPACE_ID, TestHarness,
    };

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.is_frontmost = false);

    drop(harness.mock_state.spawn_window(
        TEST_PROCESS_ID,
        TEST_WORKSPACE_ID,
        2,
        IRect::new(
            1400,
            100,
            1400 + TEST_WINDOW_WIDTH,
            100 + TEST_WINDOW_HEIGHT,
        ),
    ));
    harness.pump_frames(10);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity(),
        None,
        "a background arrival must not create a request that can never be confirmed"
    );
}

/// A width edit must change a column whose window declares no size package.
///
/// The reported symptom: `alt+minus` / `alt+equal` do nothing on a window that
/// just opened, then work a few seconds later. The `WindowServer` reports an
/// all-zero record for a fresh window (ADR 0032), the column pins its slot to the
/// size the window already presents, and that pin clamped every explicit edit
/// back to the same width — so the edit was accepted into state and produced no
/// geometry change (ADR 0057).
#[test]
fn a_width_edit_outranks_a_pinned_undeclared_column() {
    use crate::manager::WindowSizeRangeObservation;
    use crate::tests::{TestHarness, find_window_entity};

    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);

    let mut harness = harness.with_window(2, |window| {
        window.native_size_range = Some(WindowSizeRangeObservation::Undeclared);
    });
    harness
        .mock_state
        .os_set_window_frame_silently(2, IRect::new(5000, 0, 5300, 700));
    harness.pump_frames(10);

    let entity = find_window_entity(2, harness.world());
    assert!(
        harness.world().get::<FocusedMarker>(entity).is_some(),
        "fixture: the arriving window takes focus"
    );
    let width_before = harness
        .mock_state
        .actual_window_frame(2)
        .expect("the arriving window is placed")
        .width();
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow,
        })));
    harness.pump_frames(2);

    let width_after = harness
        .mock_state
        .actual_window_frame(2)
        .expect("the arriving window is still placed")
        .width();
    assert!(
        width_after > width_before,
        "an explicit width edit must resize a window that declares no package: \
         {width_before} -> {width_after}"
    );
}
