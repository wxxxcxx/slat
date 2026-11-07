//! Floating windows are the platform's to place.
//!
//! Spool keeps no retained frame for them: a command writes a frame once, the
//! platform owns the result, and an external move is adopted from the
//! observation. These tests cover the command side — the half that survives
//! after the retained-geometry layer was deleted.

use bevy::prelude::*;

use super::*;
use crate::commands::{Action, Direction, Operation};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{Floating, Position};
use crate::events::Event;

/// A window that floats and holds no strip membership.
fn floating_window(harness: &mut TestHarness, id: i32) -> Entity {
    let entity = find_window_entity(id, harness.world());
    let world = harness.world();
    for (_, mut strip) in world.query::<(Entity, &mut LayoutStrip)>().iter_mut(world) {
        strip.remove(entity);
    }
    harness.world().entity_mut(entity).insert(Floating);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    entity
}

fn harness() -> TestHarness {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(10);
    harness
}

fn origin_x(harness: &mut TestHarness, entity: Entity) -> i32 {
    harness
        .world()
        .get::<Position>(entity)
        .expect("a window position")
        .0
        .x
}

fn move_east(harness: &mut TestHarness) {
    harness
        .world()
        .write_message(Event::action_requested(Action::Window(Operation::Move(
            Direction::East,
        ))));
    harness.world().run_schedule(PreUpdate);
    harness.pump_frames(2);
}

/// A floating move reaches the platform. Nothing retains it afterwards, so the
/// frame write is the whole effect.
#[test]
fn a_floating_move_command_moves_the_frame() {
    let mut harness = harness();
    let entity = floating_window(&mut harness, 0);
    let step = harness
        .world()
        .resource::<crate::config::Config>()
        .floating_window_move_step();
    let before = origin_x(&mut harness, entity);
    harness.mock_state.clear_frame_write_log();

    move_east(&mut harness);

    assert_eq!(origin_x(&mut harness, entity), before + step);
    assert_eq!(
        harness
            .mock_state
            .requested_frame_series(0)
            .last()
            .map(|frame| frame.min.x),
        Some(before + step)
    );
}

/// Each command reads where the window is now, not a stale base, so repeated
/// moves accumulate instead of landing on the same place.
#[test]
fn successive_floating_moves_compound() {
    let mut harness = harness();
    let entity = floating_window(&mut harness, 0);
    let step = harness
        .world()
        .resource::<crate::config::Config>()
        .floating_window_move_step();
    let before = origin_x(&mut harness, entity);

    for _ in 0..3 {
        move_east(&mut harness);
    }

    assert_eq!(origin_x(&mut harness, entity), before + 3 * step);
}
