use bevy::ecs::system::RunSystemOnce as _;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

use super::*;
use crate::commands::{Action, Direction, Operation};
use crate::ecs::layout::WindowItem;
use crate::ecs::{
    ColumnScrolling, Floating, FocusedMarker, FullWidthMarker, RepositionMarker, ResizeMarker,
    SpawnCommandsExt as _,
};
use crate::events::Event;

fn harness() -> TestHarness {
    let mut harness = TestHarness::new().with_windows(4);
    harness.pump_frames(10);
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    harness
}

fn width_intent(harness: &mut TestHarness, entity: Entity) -> crate::ecs::layout::WidthIntent {
    let world = harness.world();
    world
        .query::<&crate::ecs::layout::LayoutStrip>()
        .iter(world)
        .find_map(|strip| {
            strip
                .column_state(strip.index_of(entity).ok()?)
                .map(|state| state.width)
        })
        .unwrap()
}

fn dispatch(harness: &mut TestHarness, actions: impl IntoIterator<Item = Action>) {
    for action in actions {
        harness
            .world()
            .write_message(Event::action_requested(action));
    }
    harness.world().run_schedule(PreUpdate);
}

#[test]
fn command_batch_consumes_every_directional_focus_before_os_confirmation() {
    let mut harness = harness();
    dispatch(
        &mut harness,
        std::iter::repeat_n(Action::Window(Operation::Focus(Direction::East)), 3),
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1, 2, 3]);
    harness.world().run_schedule(PreUpdate);
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn explicit_keyboard_focus_clears_column_scrolling_and_reveals_immediately() {
    let floor = crate::manager::WindowSizeRange {
        min: crate::manager::Size::new(300, 700),
        max: crate::manager::Size::new(i32::MAX, i32::MAX),
    };
    let config: crate::config::Config = (
        crate::config::MainOptions {
            column_default_mode: Some(crate::column_tabs::ColumnDefaultMode::Stack),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new().with_config(config);
    for id in 0..3 {
        harness = harness.with_window(id, |window| {
            window.native_size_range =
                Some(crate::manager::WindowSizeRangeObservation::Bounded(floor));
        });
    }
    harness = harness.with_focused_window(0);
    harness.pump_frames(20);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    let strip_entity = {
        let world = harness.world();
        let mut strips = world.query::<(Entity, &mut crate::ecs::layout::LayoutStrip)>();
        let (entity, mut strip) = strips
            .iter_mut(world)
            .find(|(_, strip)| strip.contains(entities[0]))
            .expect("window 0 belongs to a strip");
        strip.stack(entities[1]).unwrap();
        strip.stack(entities[2]).unwrap();
        entity
    };
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    harness
        .world()
        .get_mut::<crate::ecs::layout::LayoutStrip>(strip_entity)
        .unwrap()
        .set_scroll_offset_y(0, 0)
        .unwrap();
    // Keep the gesture alive across the multi-frame mock focus confirmation so
    // a zero offset can only come from reveal not running, never from timeout.
    harness
        .world()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(1)));
    let last_event = harness.world().resource::<Time>().elapsed();
    harness
        .world()
        .entity_mut(strip_entity)
        .insert(ColumnScrolling { last_event });
    let expected = {
        let strip = harness
            .world()
            .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap();
        strip
            .column_scroll_target(entities[2], strip.height_viewport(), &|_| true, false)
            .expect("the keyboard target's offset is derivable")
            .expect("the keyboard target is outside the initial viewport")
    };

    // Two South presses are one keyboard command batch. The second starts from
    // the first requested item and therefore reaches the last stacked item.
    dispatch(
        &mut harness,
        [
            Action::Window(Operation::Focus(Direction::South)),
            Action::Window(Operation::Focus(Direction::South)),
        ],
    );
    harness.pump_frames(5);

    assert!(
        harness
            .world()
            .get::<ColumnScrolling>(strip_entity)
            .is_none(),
        "an explicit keyboard focus must end manual column scrolling before reveal"
    );
    assert_eq!(
        harness
            .world()
            .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap()
            .scroll_offset_y(0),
        Some(expected),
        "the target column must reveal immediately rather than waiting for the gesture timeout"
    );
}

#[test]
fn command_batch_applies_both_maximize_toggles() {
    let mut harness = harness();
    let entity = find_window_entity(0, harness.world());
    dispatch(
        &mut harness,
        std::iter::repeat_n(Action::Window(Operation::Maximize), 2),
    );
    assert!(harness.world().get::<FullWidthMarker>(entity).is_none());
}

#[test]
fn command_batch_preserves_named_and_directional_focus_order() {
    for named_first in [true, false] {
        let mut harness = harness();
        let mut actions = vec![
            Action::FocusWindow { window_id: 1 },
            Action::Window(Operation::Focus(Direction::East)),
        ];
        if !named_first {
            actions.reverse();
        }
        dispatch(&mut harness, actions);
        assert_eq!(
            harness.mock_state.take_focus_requests(),
            if named_first { vec![1, 2] } else { vec![1, 1] },
            "named_first={named_first}"
        );
    }
}

#[test]
fn command_batch_resize_uses_requested_focus_without_forging_confirmed_focus() {
    let mut harness = harness();
    let old = find_window_entity(0, harness.world());
    let next = find_window_entity(1, harness.world());
    dispatch(
        &mut harness,
        [
            Action::Window(Operation::Focus(Direction::East)),
            Action::Window(Operation::SetWidth(0.75)),
        ],
    );
    assert_eq!(
        width_intent(&mut harness, next),
        crate::ecs::layout::WidthIntent::ViewportRatio(0.75)
    );
    assert!(harness.world().get::<ResizeMarker>(old).is_none());
    assert!(harness.world().get::<FocusedMarker>(old).is_some());
    assert!(harness.world().get::<FocusedMarker>(next).is_none());
}

#[test]
fn command_batch_invalid_action_does_not_block_later_actions() {
    let mut harness = harness();
    dispatch(
        &mut harness,
        [
            Action::Window(Operation::Focus(Direction::Nth(usize::MAX))),
            Action::FocusWindow { window_id: -1 },
            Action::Window(Operation::SetWidth(f64::NAN)),
            Action::Window(Operation::Focus(Direction::East)),
            Action::Window(Operation::SetWidth(0.5)),
        ],
    );
    let next = find_window_entity(1, harness.world());
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(
        width_intent(&mut harness, next),
        crate::ecs::layout::WidthIntent::ViewportRatio(0.5)
    );
}

fn float(harness: &mut TestHarness, id: i32) -> Entity {
    let entity = find_window_entity(id, harness.world());
    harness.world().entity_mut(entity).insert(Floating);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    entity
}

#[test]
fn explicit_center_changes_only_the_selected_window_without_focus() {
    let mut harness = harness();
    let selected = float(&mut harness, 1);
    let focused = find_window_entity(0, harness.world());
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 1,
            operation: Operation::Center,
        }],
    );
    assert!(harness.world().get::<RepositionMarker>(selected).is_some());
    assert!(harness.world().get::<RepositionMarker>(focused).is_none());
    assert!(harness.world().get::<FocusedMarker>(focused).is_some());
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn explicit_resize_does_not_resize_the_focused_window() {
    let mut harness = harness();
    let selected = float(&mut harness, 1);
    let focused = find_window_entity(0, harness.world());
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 1,
            operation: Operation::Resize {
                axis: crate::commands::ResizeAxis::Width,
                direction: crate::commands::ResizeDirection::Grow,
            },
        }],
    );
    assert!(harness.world().get::<ResizeMarker>(selected).is_some());
    assert!(harness.world().get::<ResizeMarker>(focused).is_none());
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn canonical_width_commands_reach_the_typed_dispatch_paths() {
    use crate::cli::{Invocation, parse_from};
    use crate::commands::{ResizeAxis, ResizeDirection};
    use crate::events::Event;

    for (verb, operation) in [
        (
            "grow",
            Operation::Resize {
                axis: ResizeAxis::Width,
                direction: ResizeDirection::Grow,
            },
        ),
        (
            "shrink",
            Operation::Resize {
                axis: ResizeAxis::Width,
                direction: ResizeDirection::Shrink,
            },
        ),
        ("cycle", Operation::CycleWidth),
    ] {
        let Invocation::Action {
            action,
            timeout_ms,
            json,
        } = parse_from(["spool", "window", "width", verb, "--window", "1"]).unwrap()
        else {
            panic!("window width {verb} action")
        };
        assert_eq!(
            action,
            Action::TargetedWindow {
                window_id: 1,
                operation,
            }
        );
        assert_eq!(timeout_ms, 5000);
        assert!(!json);

        let mut harness = harness();
        let selected = float(&mut harness, 1);
        let focused = find_window_entity(0, harness.world());
        harness
            .world()
            .write_message(Event::action_requested(action));
        harness.world().run_schedule(PreUpdate);
        assert!(
            harness.world().get::<ResizeMarker>(selected).is_some(),
            "window width {verb} reaches the selected floating window"
        );
        assert!(harness.world().get::<ResizeMarker>(focused).is_none());
        assert!(harness.world().get::<FocusedMarker>(focused).is_some());
        assert!(harness.mock_state.take_focus_requests().is_empty());
    }
}

#[test]
fn explicit_maximize_restores_selected_floating_window_without_focus() {
    let mut harness = harness();
    let selected = float(&mut harness, 1);
    let focused = find_window_entity(0, harness.world());
    let action = Action::TargetedWindow {
        window_id: 1,
        operation: Operation::Maximize,
    };
    dispatch(&mut harness, [action.clone()]);
    assert!(harness.world().get::<FullWidthMarker>(selected).is_some());
    assert!(harness.world().get::<FullWidthMarker>(focused).is_none());
    dispatch(&mut harness, [action]);
    assert!(harness.world().get::<FullWidthMarker>(selected).is_none());
    assert!(harness.world().get::<FocusedMarker>(focused).is_some());
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn explicit_stack_toggle_changes_selected_column_and_preserves_focus() {
    let mut harness = harness();
    let selected = find_window_entity(2, harness.world());
    let focused = find_window_entity(0, harness.world());
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 2,
            operation: Operation::ToggleStack,
        }],
    );
    let world = harness.world();
    let mut strips = world.query::<&crate::ecs::layout::LayoutStrip>();
    let strip = strips
        .iter(world)
        .find(|strip| strip.contains(selected))
        .unwrap();
    assert!(strip.column_containing(selected).is_some());
    assert!(world.get::<FocusedMarker>(focused).is_some());
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn layout_balance_uses_explicit_reference_column_not_focus() {
    use spool_shared_types::commands::SpaceLayoutOperation;
    let mut harness = harness();
    let selected = find_window_entity(2, harness.world());
    {
        let world = harness.world();
        for mut strip in world
            .query::<&mut crate::ecs::layout::LayoutStrip>()
            .iter_mut(world)
        {
            if let Some(id) = strip.column_id(selected) {
                strip
                    .set_width_intent(id, crate::ecs::layout::WidthIntent::Absolute(300.0))
                    .unwrap();
            }
        }
    }
    dispatch(
        &mut harness,
        [Action::SpaceLayout {
            space_id: Some(TEST_WORKSPACE_ID),
            operation: SpaceLayoutOperation::Balance {
                reference_column: Some(3),
            },
        }],
    );
    for id in 0..4 {
        let entity = find_window_entity(id, harness.world());
        assert_eq!(
            width_intent(&mut harness, entity),
            crate::ecs::layout::WidthIntent::Absolute(300.0)
        );
    }
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn layout_column_out_of_range_does_not_fall_back_to_focus() {
    use spool_shared_types::commands::SpaceLayoutOperation;
    let mut harness = harness();
    dispatch(
        &mut harness,
        [Action::SpaceLayout {
            space_id: Some(TEST_WORKSPACE_ID),
            operation: SpaceLayoutOperation::Balance {
                reference_column: Some(99),
            },
        }],
    );
    for id in 0..4 {
        let entity = find_window_entity(id, harness.world());
        assert!(harness.world().get::<ResizeMarker>(entity).is_none());
    }
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn explicit_layout_visibility_toggle_parks_and_restores_target_space() {
    use spool_shared_types::commands::SpaceLayoutOperation;
    let mut harness = harness();
    let action = Action::SpaceLayout {
        space_id: Some(TEST_WORKSPACE_ID),
        operation: SpaceLayoutOperation::ToggleTiledVisibility,
    };
    dispatch(&mut harness, [action.clone()]);
    let entity = find_window_entity(1, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::tiled_visibility::ParkedTile>(entity)
            .is_some()
    );
    dispatch(&mut harness, [action]);
    assert!(
        harness
            .world()
            .get::<crate::ecs::tiled_visibility::ParkedTile>(entity)
            .is_none()
    );
}

#[test]
fn explicit_display_transfer_admits_only_selected_window_without_focusing_it() {
    let mut harness = TestHarness::new()
        .with_display(2, IRect::new(1024, 0, 2048, 768), vec![3])
        .with_windows(4);
    harness.pump_frames(10);
    harness.mock_state.focus_window(0);
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    let selected = find_window_entity(1, harness.world());
    let focused = find_window_entity(0, harness.world());
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 1,
            operation: Operation::ToNextDisplay(crate::commands::MoveFocus::Stay),
        }],
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::native_space::NativeMoveOwner>(selected)
            .is_some()
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::native_space::NativeMoveOwner>(focused)
            .is_none()
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn explicit_floating_moves_accumulate_on_selected_window_without_focus() {
    let mut harness = harness();
    let selected = float(&mut harness, 1);
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 1,
            operation: Operation::Move(Direction::East),
        }],
    );
    let first = harness
        .world()
        .get::<RepositionMarker>(selected)
        .expect("selected window moved")
        .0;
    dispatch(
        &mut harness,
        [Action::TargetedWindow {
            window_id: 1,
            operation: Operation::Move(Direction::East),
        }],
    );
    let second = harness.world().get::<RepositionMarker>(selected).unwrap().0;
    assert!(second.x > first.x);
    assert_eq!(second.y, first.y);
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn checked_command_receipt_waits_for_execution_and_rejects_missing_target() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};
    let mut harness = harness();
    let (reply, received) = async_channel::bounded(1);
    harness
        .world()
        .write_message(Event::CheckedActionRequested {
            request: CheckedAction {
                request_id: "missing-window".into(),
                action: Action::TargetedWindow {
                    window_id: 999,
                    operation: Operation::Center,
                },
            },
            respond_to: reply,
        });
    assert!(received.try_recv().is_err());
    harness.world().run_schedule(PreUpdate);
    let Response::Admission(receipt) = received.try_recv().expect("execution receipt") else {
        panic!("admission response")
    };
    assert_eq!(receipt.request_id, "missing-window");
    assert_eq!(receipt.status, AdmissionStatus::Rejected);
    assert_eq!(receipt.code.as_deref(), Some("window_not_found"));
    assert!(harness.mock_state.take_focus_requests().is_empty());
}

#[test]
fn checked_native_focus_receipt_follows_actual_focus_admission() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};
    let mut harness = harness();
    for (id, expected) in [
        (1, AdmissionStatus::Accepted),
        (999, AdmissionStatus::Rejected),
    ] {
        let (reply, received) = async_channel::bounded(1);
        harness
            .world()
            .write_message(Event::CheckedActionRequested {
                request: CheckedAction {
                    request_id: id.to_string(),
                    action: Action::FocusWindow { window_id: id },
                },
                respond_to: reply,
            });
        harness.world().run_schedule(PreUpdate);
        let Response::Admission(receipt) = received.try_recv().unwrap() else {
            panic!("admission response")
        };
        assert_eq!(receipt.status, expected);
    }
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
}

#[test]
fn command_batch_floating_moves_accumulate_pending_geometry() {
    use bevy::ecs::system::RunSystemOnce;
    let mut harness = harness();
    let entity = float(&mut harness, 0);
    let before = harness
        .world()
        .run_system_once(move |windows: crate::ecs::params::Windows| {
            windows.input_frame(entity).unwrap()
        })
        .unwrap();
    let step = harness
        .world()
        .resource::<crate::config::Config>()
        .floating_window_move_step();
    dispatch(
        &mut harness,
        std::iter::repeat_n(Action::Window(Operation::Move(Direction::East)), 2),
    );
    assert_eq!(
        harness.world().get::<RepositionMarker>(entity).unwrap().0.x,
        before.min.x + 2 * step
    );
}

#[test]
fn command_batch_other_layer_toggles_use_pending_focus() {
    let mut harness = harness();
    float(&mut harness, 3);
    dispatch(
        &mut harness,
        std::iter::repeat_n(Action::Window(Operation::FocusOtherLayer), 2),
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![3, 0]);
}

#[test]
fn command_batch_does_not_redirect_hidden_pending_focus_to_old_window() {
    use crate::ecs::WindowVisibility;
    for visibility in [WindowVisibility::Hidden, WindowVisibility::Minimized] {
        let mut harness = harness();
        let old = find_window_entity(0, harness.world());
        let next = find_window_entity(1, harness.world());
        harness.world().entity_mut(next).insert(visibility);
        let before =
            [old, next].map(|entity| harness.world().get::<ResizeMarker>(entity).map(|v| v.0));
        dispatch(
            &mut harness,
            [
                Action::FocusWindow { window_id: 1 },
                Action::Window(Operation::SetWidth(0.75)),
            ],
        );
        assert_eq!(
            harness
                .world()
                .resource::<crate::ecs::focus::FocusCoordinator>()
                .snapshot()
                .requested_entity(),
            Some(next)
        );
        let after =
            [old, next].map(|entity| harness.world().get::<ResizeMarker>(entity).map(|v| v.0));
        assert_eq!(after, before);
    }
}

#[test]
fn command_batch_withdrawn_focus_intent_does_not_redirect_to_confirmed_target() {
    let mut harness = harness();
    let old = find_window_entity(0, harness.world());
    let next = find_window_entity(1, harness.world());
    dispatch(&mut harness, [Action::FocusWindow { window_id: 1 }]);
    harness.mock_state.os_withdraw_window(1);
    harness.world().write_message(Event::SpaceChanged);
    harness.world().run_schedule(Update);
    assert!(
        harness
            .world()
            .get::<crate::ecs::reconcile::WindowUnavailable>(next)
            .is_some()
    );
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity(),
        Some(next)
    );
    let old_width = width_intent(&mut harness, old);
    dispatch(&mut harness, [Action::Window(Operation::SetWidth(0.75))]);
    assert_eq!(width_intent(&mut harness, old), old_width);
    assert!(harness.world().get::<ResizeMarker>(next).is_none());
}

#[test]
fn command_batch_pending_focus_on_another_display_does_not_use_source_geometry() {
    for floating in [false, true] {
        let mut harness = harness()
            .with_display(
                EXT_DISPLAY_ID,
                IRect::new(
                    TEST_DISPLAY_WIDTH,
                    0,
                    TEST_DISPLAY_WIDTH + EXT_DISPLAY_WIDTH,
                    EXT_DISPLAY_HEIGHT,
                ),
                vec![EXT_WORKSPACE_ID],
            )
            .with_workspace_window(4, EXT_WORKSPACE_ID, |window| {
                window.frame =
                    IRect::new(TEST_DISPLAY_WIDTH + 100, 100, TEST_DISPLAY_WIDTH + 500, 600);
            });
        harness.pump_frames(5);
        let target = find_window_entity(4, harness.world());
        if floating {
            float(&mut harness, 4);
        }
        let source = find_window_entity(0, harness.world());
        dispatch(
            &mut harness,
            [
                Action::FocusWindow { window_id: 4 },
                Action::Window(Operation::SetWidth(0.75)),
                Action::Window(Operation::Center),
                Action::Window(Operation::Balance),
            ],
        );
        for entity in [source, target] {
            assert!(
                harness.world().get::<ResizeMarker>(entity).is_none(),
                "floating={floating}"
            );
            assert!(
                harness.world().get::<RepositionMarker>(entity).is_none(),
                "floating={floating}"
            );
        }
    }
}

#[cfg(feature = "lua")]
#[test]
fn command_batch_preserves_local_script_and_window_operation_order() {
    use bevy::ecs::system::RunSystemOnce;
    for script_first in [true, false] {
        let mut harness = harness();
        let snapshot = harness
            .world()
            .run_system_once(|state: crate::ecs::state::QueryStateParams| {
                state.extract_window_set()
            })
            .unwrap();
        let mut actions = vec![
            Action::Layout(snapshot.float(0).plan()),
            Action::Window(Operation::ToggleFloating),
        ];
        if !script_first {
            actions.reverse();
        }
        dispatch(&mut harness, actions);
        harness.pump_frames(5);
        let entity = find_window_entity(0, harness.world());
        assert_eq!(
            harness.world().get::<Floating>(entity).is_some(),
            !script_first
        );
    }
}

#[cfg(feature = "lua")]
#[test]
fn command_batch_preserves_script_and_named_focus_order() {
    use bevy::ecs::system::RunSystemOnce;
    for script_first in [true, false] {
        let mut harness = harness();
        let snapshot = harness
            .world()
            .run_system_once(|state: crate::ecs::state::QueryStateParams| {
                state.extract_window_set()
            })
            .unwrap();
        let mut actions = vec![
            Action::Layout(snapshot.focus(1).plan()),
            Action::FocusWindow { window_id: 2 },
        ];
        if !script_first {
            actions.reverse();
        }
        dispatch(&mut harness, actions);
        assert_eq!(
            harness.mock_state.take_focus_requests(),
            if script_first { vec![1, 2] } else { vec![2, 1] },
            "script_first={script_first}"
        );
    }
}

/// Centering brings the pointer to the display under the option that governs
/// keyboard pointer movement, and the default and the explicit target agree:
/// the keybinding and the control request share one `Center` implementation.
#[test]
fn center_moves_the_pointer_only_when_configured_to() {
    use crate::config::MainOptions;
    for (mouse_follows_focus, moves) in [(true, true), (false, false)] {
        for action in [
            Action::Window(Operation::Center),
            Action::TargetedWindow {
                window_id: 0,
                operation: Operation::Center,
            },
        ] {
            let config: crate::config::Config = (
                MainOptions {
                    mouse_follows_focus: Some(mouse_follows_focus),
                    ..Default::default()
                },
                vec![],
            )
                .into();
            let mut harness = TestHarness::new().with_config(config).with_windows(4);
            harness.pump_frames(10);
            harness.mock_state.focus_window(0);
            harness.pump_frames(5);
            harness.mock_state.take_focus_requests();
            let before = harness.mock_state.cursor_position();
            dispatch(&mut harness, [action.clone()]);
            assert_eq!(
                harness.mock_state.cursor_position() != before,
                moves,
                "mouse_follows_focus={mouse_follows_focus} for {action:?}"
            );
        }
    }
}

/// The whole point of one admission table: the intake decides whether the
/// requester is owed a receipt, never whether the action is admitted.
#[test]
fn one_action_is_admitted_the_same_way_from_either_intake() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};
    for refusing in [false, true] {
        let action = Action::Window(Operation::FocusTiled);

        let mut bus = harness();
        if refusing {
            // The exit handover is the one state that still refuses edits.
            bus.world()
                .insert_resource(crate::ecs::exit_restore::ExitInProgress);
        }
        bus.world()
            .write_message(Event::action_requested(action.clone()));
        bus.world().run_schedule(PreUpdate);
        let bus_acted = !bus.mock_state.take_focus_requests().is_empty();

        let mut wire = harness();
        if refusing {
            wire.world()
                .insert_resource(crate::ecs::exit_restore::ExitInProgress);
        }
        let (reply, received) = async_channel::bounded(1);
        wire.world().write_message(Event::CheckedActionRequested {
            request: CheckedAction {
                request_id: "intake-parity".into(),
                action,
            },
            respond_to: reply,
        });
        wire.world().run_schedule(PreUpdate);
        let Response::Admission(receipt) = received.try_recv().expect("execution receipt") else {
            panic!("admission response")
        };

        assert_eq!(
            !wire.mock_state.take_focus_requests().is_empty(),
            bus_acted,
            "refusing={refusing}: both intakes must reach the same outcome"
        );
        assert_eq!(
            receipt.status,
            if bus_acted {
                AdmissionStatus::Accepted
            } else {
                AdmissionStatus::Rejected
            },
            "refusing={refusing}: the receipt must agree with the bus outcome"
        );
        if refusing {
            assert_eq!(receipt.code.as_deref(), Some("session_not_writable"));
        }
    }
}

fn repositions(harness: &mut TestHarness) -> usize {
    let world = harness.world();
    world.query::<&RepositionMarker>().iter(world).count()
}

/// A bound Lua callback is read off the bus by the Lua worker (`lua::command_lua_handler`)
/// rather than decided by this table, and a wire request for one is refused
/// instead of owed a receipt: a handler is user code of unbounded duration, so no
/// receipt could promise that it ran.
#[test]
fn a_checked_lua_callback_is_refused_rather_than_owed_a_receipt() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};

    let mut harness = harness();
    let (reply, received) = async_channel::bounded(1);
    harness
        .world()
        .write_message(Event::CheckedActionRequested {
            request: CheckedAction {
                request_id: "lua".into(),
                action: Action::Lua(0),
            },
            respond_to: reply,
        });
    harness.world().run_schedule(PreUpdate);
    let Response::Admission(receipt) = received.try_recv().expect("execution receipt") else {
        panic!("admission response")
    };
    assert_eq!(receipt.status, AdmissionStatus::Rejected);
    assert_eq!(receipt.code.as_deref(), Some("unsupported_operation"));
}

/// Mission Control no longer refuses anything: every edit is accepted into
/// retained state, and how it converges is the realization outcome's question
/// (ADR 0011). `session_not_writable` now answers only the exit handover.
#[test]
fn mission_control_accepts_every_edit_instead_of_refusing_it() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};

    let mut harness = harness();
    harness
        .world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = true;

    let receipt = |harness: &mut TestHarness, action: Action| {
        let (reply, received) = async_channel::bounded(1);
        harness
            .world()
            .write_message(Event::CheckedActionRequested {
                request: CheckedAction {
                    request_id: "reach".into(),
                    action,
                },
                respond_to: reply,
            });
        harness.world().run_schedule(PreUpdate);
        let Response::Admission(receipt) = received.try_recv().expect("execution receipt") else {
            panic!("admission response")
        };
        receipt
    };

    let state_only = receipt(&mut harness, Action::Window(Operation::ToggleFloating));
    assert_eq!(
        state_only.status,
        AdmissionStatus::Accepted,
        "a state-only edit is accepted while realization is blocked: {:?}",
        state_only.code
    );

    let activation = receipt(
        &mut harness,
        Action::FocusSpace {
            space_id: TEST_WORKSPACE_ID,
        },
    );
    assert_ne!(
        activation.code.as_deref(),
        Some("session_not_writable"),
        "an activation is deferred by its coordinator, not refused here"
    );

    let geometry = receipt(&mut harness, Action::Window(Operation::Center));
    assert_eq!(
        geometry.status,
        AdmissionStatus::Accepted,
        "a geometry edit is accepted too; waiting for the desktop is not this gate's job anymore: {:?}",
        geometry.code
    );
    assert_ne!(geometry.code.as_deref(), Some("session_not_writable"));
}

/// The exit handover is the one place the session gate still answers: the
/// desktop is being put back the way Spool found it, so no edit is accepted
/// (ADR 0011, the owner's scope-one choice).
#[test]
fn the_exit_handover_refuses_every_edit() {
    use spool_shared_types::wire::{AdmissionStatus, CheckedAction, Response};

    let mut harness = harness();
    harness
        .world()
        .insert_resource(crate::ecs::exit_restore::ExitInProgress);
    let receipt = |harness: &mut TestHarness, action: Action| {
        let (reply, received) = async_channel::bounded(1);
        harness
            .world()
            .write_message(Event::CheckedActionRequested {
                request: CheckedAction {
                    request_id: "handover".into(),
                    action,
                },
                respond_to: reply,
            });
        harness.world().run_schedule(PreUpdate);
        let Response::Admission(receipt) = received.try_recv().expect("execution receipt") else {
            panic!("admission response")
        };
        receipt
    };

    for action in [
        Action::Window(Operation::Center),
        Action::Window(Operation::ToggleFloating),
        Action::FocusSpace {
            space_id: TEST_WORKSPACE_ID,
        },
        Action::PrintState,
    ] {
        let refused = receipt(&mut harness, action.clone());
        assert_eq!(
            refused.status,
            AdmissionStatus::Rejected,
            "{action:?} must be refused while the desktop is handed back"
        );
        assert_eq!(refused.code.as_deref(), Some("session_not_writable"));
    }
}

fn phase(harness: &mut TestHarness) -> crate::lifecycle::Phase {
    harness
        .world()
        .resource::<crate::lifecycle::Lifecycle>()
        .phase()
}

/// A quitted session closes through the same decision a checked request uses,
/// and only once: the bus path used to stop without marking the session at all.
#[test]
fn a_bus_quit_stops_the_session_once() {
    let mut harness = harness();
    assert_eq!(phase(&mut harness), crate::lifecycle::Phase::Running);

    dispatch(&mut harness, [Action::Quit]);
    assert_eq!(phase(&mut harness), crate::lifecycle::Phase::Stopping);
    assert_eq!(harness.mock_state.take_quit_requests(), 1);

    dispatch(&mut harness, [Action::Quit]);
    assert_eq!(
        harness.mock_state.take_quit_requests(),
        0,
        "a session already stopping must not stop again"
    );
}

/// `Center` and `Snap` reach the strip through the one admission table, and since
/// ADR 0011 the table does not refuse them for the session's state: the same
/// state edit lands whether Mission Control is open or not.
///
/// Both are *anchored* reveals: the command names the screen x the focused
/// window's left edge should take, and the target is that x minus the column's
/// layout x, clamped into the same range a gesture or a focus reveal uses. They
/// are two modes of one writer, not two writers. The strip is displaced first,
/// because at its resting offset both anchors are already satisfied and a reveal
/// that changes nothing writes nothing.
#[test]
fn center_and_snap_anchor_the_strip_within_its_clamped_range() {
    for operation in [Operation::Center, Operation::Snap] {
        for overview in [false, true] {
            let mut harness = harness();
            let focused = find_window_entity(0, harness.world());
            let strip_entity = {
                let world = harness.world();
                world
                    .query::<(Entity, &crate::ecs::layout::LayoutStrip)>()
                    .iter(world)
                    .find(|(_, strip)| strip.contains(focused))
                    .map(|(entity, _)| entity)
                    .expect("the focused window has a strip")
            };
            let resting = crate::manager::Origin::new(-300, TEST_MENUBAR_HEIGHT);
            harness
                .world()
                .entity_mut(strip_entity)
                .insert(crate::ecs::StripOffset(resting));
            harness
                .world()
                .entity_mut(strip_entity)
                .remove::<RepositionMarker>();
            if overview {
                harness
                    .world()
                    .resource_mut::<crate::ecs::MissionControlActive>()
                    .0 = true;
            }
            dispatch(&mut harness, [Action::Window(operation.clone())]);
            // Four 400-point columns on the 1024-point display: the visible range
            // is -1200..=624, so both anchors are inside it. `Snap` puts the first
            // column's left edge at the viewport's left edge (offset 0), `Center`
            // centers the 400-point window (offset 312).
            let expected = if matches!(operation, Operation::Snap) {
                0
            } else {
                312
            };
            assert_eq!(
                harness
                    .world()
                    .get::<crate::ecs::StripOffset>(strip_entity)
                    .expect("the strip retains an offset")
                    .0,
                crate::manager::Origin::new(expected, TEST_MENUBAR_HEIGHT),
                "{operation:?} (Mission Control open: {overview})"
            );
            assert!(
                repositions(&mut harness) > 0,
                "{operation:?} must reach the strip (Mission Control open: {overview})"
            );
        }
    }
}

/// The pointer move `Center` performs is an immediate side effect with no later
/// realization, so it is skipped while the session is not moving the pointer —
/// while Mission Control is open — and the centering still lands (ADR 0011).
#[test]
fn centering_skips_the_pointer_move_while_mission_control_is_open() {
    use crate::config::{Config, MainOptions};

    let config: Config = (
        MainOptions {
            mouse_follows_focus: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut open = TestHarness::new()
        .with_config(config.clone())
        .with_windows(2);
    open.pump_frames(10);
    open.mock_state.take_focus_requests();
    open.world()
        .resource_mut::<crate::ecs::MissionControlActive>()
        .0 = true;
    let before = open.mock_state.cursor_position();
    dispatch(&mut open, [Action::Window(Operation::Center)]);
    assert_eq!(
        open.mock_state.cursor_position(),
        before,
        "the pointer does not move while the overview is open"
    );
    assert!(
        repositions(&mut open) > 0,
        "the centering itself is still an accepted state edit"
    );

    let mut closed = TestHarness::new().with_config(config).with_windows(2);
    closed.pump_frames(10);
    closed.mock_state.take_focus_requests();
    let before = closed.mock_state.cursor_position();
    dispatch(&mut closed, [Action::Window(Operation::Center)]);
    assert_ne!(
        closed.mock_state.cursor_position(),
        before,
        "with the overview closed the pointer follows the centering again"
    );
}

/// The same pointer rule, for a Space the display is not showing. The window
/// being centered is not on screen there, so there is no arriving focus for the
/// pointer to follow: warping would move it onto a display the user is not
/// looking at, which is the one thing `mouse_follows_focus` must not do. The
/// centering itself is still admitted and lands.
#[test]
fn centering_a_hidden_spaces_window_skips_the_pointer_move() {
    use crate::config::{Config, MainOptions};
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::Messages;

    const HIDDEN: WorkspaceId = TEST_WORKSPACE_ID + 7;
    let config: Config = (
        MainOptions {
            mouse_follows_focus: Some(true),
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, HIDDEN],
        )
        .with_windows(2)
        .with_workspace_window(9, HIDDEN, |_| {});
    harness.pump_frames(30);
    harness.mock_state.take_focus_requests();

    let before = harness.mock_state.cursor_position();
    let receipt = {
        let (reply, received) = async_channel::bounded(1);
        harness
            .world()
            .write_message(Event::CheckedActionRequested {
                request: spool_shared_types::wire::CheckedAction {
                    request_id: "hidden-space-center".into(),
                    action: Action::TargetedWindow {
                        window_id: 9,
                        operation: Operation::Center,
                    },
                },
                respond_to: reply,
            });
        harness
            .world()
            .run_system_once(crate::commands::dispatch_actions)
            .unwrap();
        harness.world().resource_mut::<Messages<Event>>().clear();
        let spool_shared_types::wire::Response::Admission(receipt) =
            received.try_recv().expect("admission receipt")
        else {
            panic!("admission response")
        };
        receipt
    };
    harness.pump_frames(30);

    assert_eq!(
        receipt.status,
        spool_shared_types::wire::AdmissionStatus::Accepted,
        "{:?}",
        receipt.code
    );
    assert_eq!(
        harness.mock_state.cursor_position(),
        before,
        "centering an off-screen Space's window must not steal the pointer"
    );
    assert!(
        harness.mock_state.position_write_attempts(9) > 0
            || harness.mock_state.frame_write_attempts(9) > 0,
        "the centering itself must still reach the native surface"
    );
}

#[test]
fn dispatched_toggle_floating_flips_the_focused_window() {
    let mut harness = harness();
    let entity = find_window_entity(0, harness.world());
    dispatch(&mut harness, [Action::Window(Operation::ToggleFloating)]);
    assert!(harness.world().get::<Floating>(entity).is_some());
}

#[test]
fn dispatched_window_toggle_tiled_visibility_parks_and_restores() {
    let mut harness = harness();
    let entity = find_window_entity(1, harness.world());
    dispatch(
        &mut harness,
        [Action::Window(Operation::ToggleTiledVisibility)],
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::tiled_visibility::ParkedTile>(entity)
            .is_some()
    );
    dispatch(
        &mut harness,
        [Action::Window(Operation::ToggleTiledVisibility)],
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::tiled_visibility::ParkedTile>(entity)
            .is_none()
    );
}

#[test]
fn dispatched_quit_reaches_the_manager_once() {
    use crate::manager::{MockWindowManagerApi, WindowManager};
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(0));
    let recorded = Arc::clone(&calls);
    let mut manager = MockWindowManagerApi::new();
    manager.expect_quit().times(1).returning(move || {
        *recorded.lock().unwrap() += 1;
        Ok(())
    });
    let mut app = App::new();
    app.add_message::<Event>()
        .init_resource::<crate::lifecycle::Lifecycle>()
        .insert_resource(WindowManager(Box::new(manager)))
        .add_systems(PreUpdate, crate::commands::dispatch_actions);
    app.world_mut()
        .write_message(Event::action_requested(Action::Quit));
    app.update();
    assert_eq!(*calls.lock().unwrap(), 1);
}

fn tabs_fixture() -> (
    TestHarness,
    Entity,
    Vec<Entity>,
    crate::ecs::layout::ColumnId,
    Vec<crate::ecs::layout::StackItemId>,
) {
    let mut harness = TestHarness::new();
    for id in 0..3 {
        harness = harness.with_window(id, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                crate::manager::WindowSizeRange {
                    min: crate::manager::Size::new(100, 300),
                    max: crate::manager::Size::new(400, 1000),
                },
            ));
        });
    }
    harness = harness.with_focused_window(0);
    harness.pump_frames(20);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    let strip_entity = {
        let world = harness.world();
        let (entity, mut strip) = world
            .query::<(Entity, &mut crate::ecs::layout::LayoutStrip)>()
            .iter_mut(world)
            .find(|(_, strip)| strip.contains(entities[0]))
            .expect("window 0 belongs to a strip");
        strip.stack(entities[1]).unwrap();
        strip.stack(entities[2]).unwrap();
        entity
    };
    harness.mock_state.focus_window(0);
    harness.pump_frames(10);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let (column, items) = {
        let strip = harness
            .world()
            .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap();
        (
            strip.column_id(entities[0]).unwrap(),
            strip
                .column_height_items(0)
                .unwrap()
                .iter()
                .map(WindowItem::id)
                .collect::<Vec<_>>(),
        )
    };
    (harness, strip_entity, entities, column, items)
}

fn tabs_step(
    direction: crate::commands::FocusStep,
    target: spool_shared_types::commands::TabsCommandTarget,
) -> Action {
    Action::TabsStep { direction, target }
}

fn tabs_scroll(delta: f64) -> Action {
    Action::TabsScroll {
        delta,
        target: spool_shared_types::commands::TabsCommandTarget::Focused,
        threshold: None,
    }
}

fn focus_entity_without_raise(harness: &mut TestHarness, entity: Entity) {
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(entity, false);
        })
        .unwrap();
}

fn focus_entity_with_raise(harness: &mut TestHarness, entity: Entity) {
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(entity, true);
        })
        .unwrap();
}

fn remove_safe_focus_context(harness: &mut TestHarness) {
    harness
        .world()
        .run_system_once(
            |mut commands: Commands, focused: Query<Entity, With<FocusedMarker>>| {
                for entity in &focused {
                    commands.entity(entity).insert(
                        crate::ecs::reconcile::WindowUnavailable::suspended(
                            None,
                            false,
                            Duration::ZERO,
                        ),
                    );
                }
            },
        )
        .unwrap();
}

fn clear_focused_markers(harness: &mut TestHarness) {
    harness
        .world()
        .run_system_once(
            |mut commands: Commands, focused: Query<Entity, With<FocusedMarker>>| {
                for entity in &focused {
                    commands.entity(entity).remove::<FocusedMarker>();
                }
            },
        )
        .unwrap();
}

#[test]
fn dispatched_tabs_next_focuses_only_the_new_representative() {
    let (mut harness, strip_entity, entities, column, items) = tabs_fixture();
    let focus_writes = harness.mock_state.focus_write_attempts();
    let owned = harness
        .world()
        .query_filtered::<Entity, With<crate::ecs::column_tabs_presentation::TabsOwned>>()
        .iter(harness.world())
        .collect::<Vec<_>>();
    assert_eq!(owned.len(), 3, "all members of all Tabs items are owned");

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip_entity, column),
        Some(items[1])
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    harness.pump_frames(10);
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);

    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "confirmed focus consumes the Tabs grant"
    );
    for (entity, with_strip) in [
        (entities[0], true),
        (entities[1], true),
        (entities[2], false),
    ] {
        harness
            .world()
            .trigger(crate::ecs::RaiseWindow { entity, with_strip });
        assert!(harness.mock_state.take_raise_requests().is_empty());
    }
}

#[test]
fn dispatched_tabs_scroll_accumulates_then_focuses_only_the_new_representative_once() {
    let (mut harness, strip_entity, _entities, column, items) = tabs_fixture();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(&mut harness, [tabs_scroll(0.6), tabs_scroll(0.6)]);
    harness.pump_frames(3);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip_entity, column),
        Some(items[1])
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn confirmed_tabs_permit_is_not_reused_by_another_focus_or_raise() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    let focus_writes = harness.mock_state.focus_write_attempts();
    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);

    clear_focused_markers(&mut harness);
    focus_entity_with_raise(&mut harness, entities[0]);
    harness.world().trigger(crate::ecs::RaiseWindow {
        entity: entities[2],
        with_strip: false,
    });

    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
}

#[test]
fn submitted_tabs_permit_cannot_authorize_a_second_focus_or_raise() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.world().run_schedule(Update);

    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
    assert!(harness.mock_state.take_raise_requests().is_empty());

    // The native focus request has been submitted but has not been confirmed by
    // the mock event queue yet. A duplicate explicit focus and an ordinary raise
    // must both find the one-shot permit already consumed.
    remove_safe_focus_context(&mut harness);
    focus_entity_with_raise(&mut harness, entities[1]);
    harness.world().trigger(crate::ecs::RaiseWindow {
        entity: entities[1],
        with_strip: false,
    });
    harness.world().run_schedule(Update);

    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
}

#[test]
fn tabs_focus_without_a_permit_and_without_safe_context_is_blocked() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    remove_safe_focus_context(&mut harness);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let focus_writes = harness.mock_state.focus_write_attempts();

    focus_entity_without_raise(&mut harness, entities[1]);

    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_writes);
    let snapshot = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .snapshot();
    assert_eq!(
        snapshot.requested_blocker(),
        Some("no_raise_safe_focus_path")
    );
}

#[test]
fn tabs_focus_without_a_permit_uses_safe_focus_only_context() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let focus_writes = harness.mock_state.focus_write_attempts();

    focus_entity_without_raise(&mut harness, entities[1]);
    harness.pump_frames(2);

    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
}

#[test]
fn selection_revision_refreshes_every_tabs_member_generation() {
    let (mut harness, strip_entity, _entities, column, items) = tabs_fixture();
    let before = harness
        .world()
        .query::<(Entity, &crate::ecs::column_tabs_presentation::TabsOwned)>()
        .iter(harness.world())
        .map(|(entity, owned)| (entity, owned.presentation_generation()))
        .collect::<Vec<_>>();

    assert!(
        harness
            .world()
            .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .set(strip_entity, column, items[2])
    );
    harness.world().run_schedule(Update);

    for (entity, old_generation) in before {
        let owned = harness
            .world()
            .get::<crate::ecs::column_tabs_presentation::TabsOwned>(entity)
            .expect("membership is unchanged");
        assert_ne!(
            owned.presentation_generation(),
            old_generation,
            "every member must refresh even when ownership identity did not change"
        );
    }
}

#[test]
fn stale_generation_before_native_submission_is_refused() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.app.add_observer(
        |trigger: On<crate::ecs::focus::FocusWindow>,
         mut presentation: ResMut<crate::ecs::column_tabs_presentation::TabsPresentationState>| {
            if trigger.event().tabs_raise.is_some() {
                presentation.invalidate_for_test();
            }
        },
    );
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_writes);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none()
    );
}

#[test]
fn failed_tabs_focus_submission_clears_the_one_shot_permit() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    harness.mock_state.fail_focus_requests(true);

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none()
    );
}

#[derive(Clone, Copy, Debug)]
enum TabsStaleBeforeSubmit {
    Ownership,
    Generation,
    MarkerGeneration,
    Incarnation,
    Selection,
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one table-driven regression keeps the three stale coordinates under identical submit assertions"
)]
fn tabs_submit_revalidation_rejects_stale_ownership_generation_incarnation_and_selection() {
    for stale in [
        TabsStaleBeforeSubmit::Ownership,
        TabsStaleBeforeSubmit::Generation,
        TabsStaleBeforeSubmit::MarkerGeneration,
        TabsStaleBeforeSubmit::Incarnation,
        TabsStaleBeforeSubmit::Selection,
    ] {
        let (mut harness, strip_entity, entities, column, items) = tabs_fixture();
        let target = entities[1];
        let focus_with_raise = harness.mock_state.focus_with_raise_attempts();
        harness
            .world()
            .insert_resource(crate::ecs::focus::FocusSubmissionGate {
                hold: true,
                held: false,
            });

        dispatch(
            &mut harness,
            [tabs_step(
                crate::commands::FocusStep::Next,
                spool_shared_types::commands::TabsCommandTarget::Focused,
            )],
        );
        harness.pump_frames(1);

        assert!(
            harness
                .world()
                .resource::<crate::ecs::focus::FocusSubmissionGate>()
                .held,
            "{stale:?}: the activation must reach the submit gate"
        );
        assert!(
            harness
                .world()
                .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
                .permit()
                .is_some(),
            "{stale:?}: the typed permit must be registered before the mutation"
        );
        assert_eq!(
            harness.mock_state.focus_with_raise_attempts(),
            focus_with_raise,
            "{stale:?}: no native focus may happen while the request is queued"
        );

        match stale {
            TabsStaleBeforeSubmit::Ownership => {
                harness
                    .world()
                    .entity_mut(target)
                    .remove::<crate::ecs::column_tabs_presentation::TabsOwned>();
            }
            TabsStaleBeforeSubmit::Generation => {
                harness
                    .world()
                    .resource_mut::<crate::ecs::column_tabs_presentation::TabsPresentationState>()
                    .invalidate_for_test();
            }
            TabsStaleBeforeSubmit::MarkerGeneration => {
                let owned = *harness
                    .world()
                    .get::<crate::ecs::column_tabs_presentation::TabsOwned>(target)
                    .expect("the fixture owns the target");
                harness.world().entity_mut(target).insert(
                    crate::ecs::column_tabs_presentation::TabsOwned::new(
                        owned.ownership(),
                        owned.presentation_generation().wrapping_add(1).max(1),
                    ),
                );
            }
            TabsStaleBeforeSubmit::Incarnation => {
                let current = harness
                    .world()
                    .get::<crate::manager::Window>(target)
                    .unwrap()
                    .incarnation();
                harness
                    .mock_state
                    .replace_window_incarnation_for_test(1, current.wrapping_add(1).max(1));
            }
            TabsStaleBeforeSubmit::Selection => {
                assert!(
                    harness
                        .world()
                        .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
                        .set(strip_entity, column, items[2])
                );
            }
        }

        harness
            .world()
            .resource_mut::<crate::ecs::focus::FocusSubmissionGate>()
            .hold = false;
        harness
            .world()
            .run_system_once(crate::ecs::focus::reconcile_activation)
            .unwrap();
        harness
            .world()
            .run_system_once(crate::ecs::column_tabs_presentation::maintain_tabs_raise_permit)
            .unwrap();

        assert_eq!(
            harness.mock_state.focus_with_raise_attempts(),
            focus_with_raise,
            "{stale:?}: submit-time revalidation must produce no focus_with_raise"
        );
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "{stale:?}: stale authorization must not raise"
        );
        assert!(
            harness
                .world()
                .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
                .permit()
                .is_none(),
            "{stale:?}: the stale permit must be cleared"
        );
        let diagnostics = harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics();
        assert_ne!(
            diagnostics["activation"]["outcome"], "confirmed",
            "{stale:?}: a stale request must not be recorded as confirmed"
        );
        assert_ne!(
            harness
                .world()
                .resource::<crate::ecs::focus::FocusCoordinator>()
                .snapshot()
                .confirmed_entity(),
            Some(target),
            "{stale:?}: stale submit must not publish the target as confirmed focus"
        );
        if !matches!(stale, TabsStaleBeforeSubmit::Incarnation) {
            assert_eq!(
                diagnostics["activation"]["blocker"], "tabs_raise_stale",
                "{stale:?}: rejection must come from Tabs submit revalidation"
            );
        }
    }
}

#[test]
fn queued_tabs_focus_revalidates_stale_permit_at_submit() {
    let (mut harness, strip_entity, entities, column, items) = tabs_fixture();
    let target = entities[1];
    let focus_with_raise = harness.mock_state.focus_with_raise_attempts();
    harness
        .world()
        .insert_resource(crate::ecs::focus::FocusSubmissionGate {
            hold: true,
            held: false,
        });

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusSubmissionGate>()
            .held
    );
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .snapshot()
            .requested_entity(),
        Some(target),
        "FocusWindow must be awaiting native submission"
    );
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()["activation"]["attempted"],
        false
    );
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_some()
    );
    assert!(
        harness
            .world()
            .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .set(strip_entity, column, items[2]),
        "a new selection must bump the revision while the request is queued"
    );

    harness
        .world()
        .resource_mut::<crate::ecs::focus::FocusSubmissionGate>()
        .hold = false;
    harness
        .world()
        .run_system_once(crate::ecs::focus::reconcile_activation)
        .unwrap();
    harness
        .world()
        .run_system_once(crate::ecs::column_tabs_presentation::maintain_tabs_raise_permit)
        .unwrap();

    let diagnostics = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .activation_diagnostics();
    assert_eq!(diagnostics["activation"]["attempted"], false);
    assert_eq!(diagnostics["activation"]["outcome"], "blocked");
    assert_eq!(diagnostics["activation"]["blocker"], "tabs_raise_stale");
    assert_eq!(
        harness.mock_state.focus_with_raise_attempts(),
        focus_with_raise
    );
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none()
    );
}

#[test]
fn tabs_focus_exhaustion_clears_raise_permit() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    let target = entities[1];
    let focus_with_raise = harness.mock_state.focus_with_raise_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.world().run_schedule(Update);

    assert_eq!(
        harness.mock_state.focus_with_raise_attempts(),
        focus_with_raise + 1,
        "the authorized Tabs focus must make its one native attempt"
    );
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_some(),
        "the permit remains active while the activation is unconfirmed"
    );

    harness
        .mock_state
        .update_app(TEST_PROCESS_ID, |app| app.focused_window_id = None);
    harness.mock_state.drain_events();
    harness.world().resource_mut::<Messages<Event>>().clear();
    for _ in 0..5 {
        harness
            .world()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(5));
        harness
            .world()
            .run_system_once(crate::ecs::focus::activation::verify_activation)
            .unwrap();
        harness
            .world()
            .run_system_once(crate::ecs::column_tabs_presentation::maintain_tabs_raise_permit)
            .unwrap();
    }

    let diagnostics = harness
        .world()
        .resource::<crate::ecs::focus::FocusCoordinator>()
        .activation_diagnostics();
    assert_eq!(diagnostics["activation"]["outcome"], "exhausted");
    assert_eq!(diagnostics["activation"]["readbacks"], 3);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "readback exhaustion must clear the one-shot Tabs permit"
    );

    for _ in 0..2 {
        harness.world().trigger(crate::ecs::RaiseWindow {
            entity: target,
            with_strip: false,
        });
        harness.world().run_schedule(Update);
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "an exhausted permit must not authorize a later raise"
        );
    }
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "an exhausted permit must not remain available to a direct Tabs raise"
    );
}

#[test]
fn dispatched_tabs_previous_focuses_only_the_new_representative() {
    let (mut harness, strip_entity, _entities, column, items) = tabs_fixture();
    // Establish "third is current" through the same explicit user-selection path
    // the bar uses, then drain that action's focus/raise. The test below is about
    // Previous selecting the prior item and submitting exactly one new focus.
    let generation = harness
        .world()
        .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
        .expect("fixture strip")
        .structure_revision();
    dispatch(
        &mut harness,
        [Action::TabsSelect {
            space_id: TEST_WORKSPACE_ID,
            column_id: column.0,
            item_id: items[2].0,
            generation,
        }],
    );
    harness.pump_frames(3);
    harness.mock_state.focus_window(2);
    harness.pump_frames(3);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Previous,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip_entity, column),
        Some(items[1])
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn dispatched_tabs_new_selection_invalidates_the_old_grant() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    let focus_writes = harness.mock_state.focus_write_attempts();
    dispatch(
        &mut harness,
        [
            tabs_step(
                crate::commands::FocusStep::Next,
                spool_shared_types::commands::TabsCommandTarget::Focused,
            ),
            tabs_step(
                crate::commands::FocusStep::Next,
                spool_shared_types::commands::TabsCommandTarget::Focused,
            ),
        ],
    );
    harness.pump_frames(3);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![2],
        "only the latest selection may submit a focus request"
    );
    assert_eq!(harness.mock_state.focus_write_attempts() - focus_writes, 1);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none()
    );
    for entity in [entities[0], entities[1]] {
        harness.world().trigger(crate::ecs::RaiseWindow {
            entity,
            with_strip: false,
        });
        assert!(harness.mock_state.take_raise_requests().is_empty());
    }
}

#[test]
fn tabs_grant_stales_on_selection_or_ownership_change() {
    let (mut harness, strip_entity, entities, column, items) = tabs_fixture();
    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.world().run_schedule(Update);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_some(),
        "requested focus leaves the grant active until confirmation"
    );

    harness
        .world()
        .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .set(strip_entity, column, items[2]);
    harness.world().trigger(crate::ecs::RaiseWindow {
        entity: entities[1],
        with_strip: false,
    });
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "an old selection revision cannot authorize a raise"
    );

    harness
        .world()
        .entity_mut(entities[1])
        .insert(crate::ecs::Floating);
    harness.world().run_schedule(Update);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "losing Tabs ownership revokes the grant"
    );
}

/// The ownership projection judges the grant against the state it is about to
/// publish, before the ownership markers and native incarnations are re-read.
#[test]
fn the_ownership_projection_clears_a_grant_it_no_longer_publishes() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.world().run_schedule(Update);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_some(),
        "the requested focus leaves the grant active until confirmation"
    );

    harness
        .world()
        .resource_mut::<crate::ecs::column_tabs_presentation::TabsPresentationState>()
        .invalidate_for_test();
    harness
        .world()
        .run_system_once(crate::ecs::column_tabs_presentation::maintain_tabs_owned)
        .unwrap();

    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "a grant that names a superseded presentation generation is stale"
    );
}

/// The Tabs grant decision points ask one predicate; none of them re-lists the
/// grant's fields.
///
/// The grants' fields are private to `column_tabs_presentation`, so a hand-written
/// comparison outside that module cannot compile. This assertion states the
/// invariant and fails if the comparison is copied a second time inside it.
#[test]
fn the_grant_comparison_lives_in_one_implementation() {
    let focus = include_str!("../ecs/focus.rs");
    for field in [
        "presentation_generation",
        "selection_revision",
        "can_submit",
    ] {
        assert!(
            !focus.contains(field),
            "focus.rs must ask the grant predicate instead of comparing `{field}`"
        );
    }
    let runtime = include_str!("../ecs/column_tabs_presentation.rs");
    assert_eq!(
        runtime.matches("fn is_current").count(),
        1,
        "the grant comparison must have exactly one implementation"
    );
}

#[test]
fn dispatched_tabs_pointer_target_focuses_the_new_representative() {
    let (mut harness, strip_entity, entities, column, items) = tabs_fixture();
    let frame = harness
        .world()
        .get::<crate::ecs::DesiredWindowFrame>(entities[0])
        .expect("Tabs member has a target frame")
        .0;
    harness.mock_state.set_cursor_position(IVec2::new(
        i32::midpoint(frame.min.x, frame.max.x),
        i32::midpoint(frame.min.y, frame.max.y),
    ));
    harness
        .world()
        .entity_mut(strip_entity)
        .insert(crate::ecs::StripOffset(crate::manager::Origin::new(0, 0)));
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Pointer,
        )],
    );
    harness.pump_frames(3);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip_entity, column),
        Some(items[1])
    );
    assert_eq!(harness.mock_state.take_focus_requests(), vec![1]);
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn dispatched_tabs_clamp_does_not_focus_or_raise() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    for _ in 0..2 {
        dispatch(
            &mut harness,
            [tabs_step(
                crate::commands::FocusStep::Next,
                spool_shared_types::commands::TabsCommandTarget::Focused,
            )],
        );
        harness.pump_frames(2);
    }
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert!(harness.mock_state.take_raise_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_writes);
}

#[test]
fn dispatched_tabs_tab_target_focuses_only_its_native_representative() {
    let (mut harness, strip_entity, entities, column, _) = tabs_fixture();
    {
        let mut strip = harness
            .world()
            .get_mut::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap();
        strip
            .convert_to_tab_group(entities[1], entities[2])
            .expect("fixture tab group");
    }
    harness.mock_state.focus_window(0);
    harness.pump_frames(10);
    let (target_item, representative) = {
        let strip = harness
            .world()
            .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap();
        let item = strip.column_height_items(0).unwrap()[1].clone();
        (item.id(), item.members()[0])
    };
    let representative_id = harness
        .world()
        .get::<crate::manager::Window>(representative)
        .expect("representative window")
        .id();
    let owned = harness
        .world()
        .query_filtered::<Entity, With<crate::ecs::column_tabs_presentation::TabsOwned>>()
        .iter(harness.world())
        .collect::<Vec<_>>();
    assert_eq!(owned.len(), 3, "all native tabs remain Tabs-owned");
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);

    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .get(strip_entity, column),
        Some(target_item)
    );
    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![representative_id],
        "only the native tab representative is focused"
    );
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn ordinary_focus_on_tabs_item_raises_exact_target() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    harness.mock_state.take_order_raise_requests();
    harness.mock_state.set_window_order_in_session(vec![
        (1, TEST_PROCESS_ID),
        (0, TEST_PROCESS_ID),
        (2, TEST_PROCESS_ID),
    ]);
    let focus_with_raise = harness.mock_state.focus_with_raise_attempts();
    let focus_writes = harness.mock_state.focus_write_attempts();

    dispatch(&mut harness, [Action::FocusWindow { window_id: 1 }]);
    harness.pump_frames(5);

    assert_eq!(
        harness.mock_state.take_focus_requests(),
        vec![1],
        "ordinary explicit focus must move focus to the requested Tabs item"
    );
    assert_eq!(
        harness.mock_state.focus_with_raise_attempts(),
        focus_with_raise + 1,
        "the exact Tabs target must receive the one authorized focus-with-raise"
    );
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_writes + 1);
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "no non-target Tabs member may receive an accessibility raise"
    );
    assert!(
        harness.mock_state.take_order_raise_requests().is_empty(),
        "an already-correct order must not trigger the repair primitive"
    );
}

#[test]
fn internal_focus_only_on_tabs_item_stays_zero_raise() {
    let (mut harness, _strip_entity, entities, _column, _items) = tabs_fixture();
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    harness.mock_state.take_order_raise_requests();
    let focus_with_raise = harness.mock_state.focus_with_raise_attempts();

    focus_entity_without_raise(&mut harness, entities[1]);
    harness.pump_frames(5);

    assert_eq!(
        harness.mock_state.focus_with_raise_attempts(),
        focus_with_raise,
        "focus-only must never take the focus-with-raise path"
    );
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "focus-only must not issue an accessibility raise"
    );
    assert!(
        harness.mock_state.take_order_raise_requests().is_empty(),
        "focus-only must not issue an order repair"
    );
}

#[test]
fn tabs_focus_repairs_stale_order_once_and_then_clears_permit() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.mock_state.set_focus_with_raise_reorders(false);
    harness.mock_state.set_order_raise_reorders(true);
    harness.mock_state.set_window_order_in_session(vec![
        (0, TEST_PROCESS_ID),
        (2, TEST_PROCESS_ID),
        (1, TEST_PROCESS_ID),
    ]);
    harness.mock_state.take_order_raise_requests();
    let focus_with_raise = harness.mock_state.focus_with_raise_attempts();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(6);

    assert_eq!(
        harness.mock_state.focus_with_raise_attempts(),
        focus_with_raise + 1,
        "Tabs step must still make exactly its one focus/raise submission"
    );
    assert_eq!(
        harness.mock_state.take_order_raise_requests(),
        vec![1],
        "confirmed focus with stale order must repair the exact target once"
    );
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "the permit clears only after the repaired order is verified"
    );
}

#[test]
fn tabs_raise_permit_stays_until_order_is_verified() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.mock_state.set_focus_with_raise_reorders(false);
    harness.mock_state.set_order_raise_reorders(false);
    harness.mock_state.set_window_order_in_session(vec![
        (0, TEST_PROCESS_ID),
        (2, TEST_PROCESS_ID),
        (1, TEST_PROCESS_ID),
    ]);
    harness.mock_state.take_order_raise_requests();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    let mut repairs = Vec::new();
    for _ in 0..8 {
        harness.pump_frames(1);
        repairs.extend(harness.mock_state.take_order_raise_requests());
        if !repairs.is_empty() {
            break;
        }
    }

    assert_eq!(repairs, vec![1]);
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_some(),
        "focus confirmation plus an unverified order is not completion"
    );

    harness.mock_state.set_window_order_in_session(vec![
        (1, TEST_PROCESS_ID),
        (0, TEST_PROCESS_ID),
        (2, TEST_PROCESS_ID),
    ]);
    harness.pump_frames(1);

    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none(),
        "a later verified order completes the existing permit"
    );
    assert!(
        harness.mock_state.take_order_raise_requests().is_empty(),
        "verification must not trigger an additional repair"
    );
}

#[test]
fn tabs_focus_with_correct_order_does_not_repair() {
    let (mut harness, _strip_entity, _entities, _column, _items) = tabs_fixture();
    harness.mock_state.set_focus_with_raise_reorders(false);
    harness.mock_state.set_window_order_in_session(vec![
        (1, TEST_PROCESS_ID),
        (0, TEST_PROCESS_ID),
        (2, TEST_PROCESS_ID),
    ]);
    harness.mock_state.take_order_raise_requests();

    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(6);

    assert!(
        harness.mock_state.take_order_raise_requests().is_empty(),
        "an already-correct WindowServer order must not be repaired"
    );
    assert!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsRaiseState>()
            .permit()
            .is_none()
    );
}

#[test]
fn minimized_and_hidden_tabs_members_are_identified_by_window_id_and_excluded() {
    for visibility in [
        crate::ecs::WindowVisibility::Minimized,
        crate::ecs::WindowVisibility::Hidden,
    ] {
        let (mut harness, strip_entity, entities, column, _items) = tabs_fixture();
        let target = entities[1];
        let target_item = harness
            .world()
            .get::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .find(|item| item.members().contains(&target))
            .unwrap()
            .id();
        assert!(
            harness
                .world()
                .resource_mut::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
                .set(strip_entity, column, target_item)
        );
        harness.pump_frames(2);

        let visible_member = harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::ColumnTabsDiagnostics>()
            .snapshot
            .as_ref()
            .unwrap()
            .columns
            .iter()
            .flat_map(|column| &column.items)
            .flat_map(|item| &item.members)
            .find(|member| member.window_id == Some(1))
            .expect("the visible Tabs member is diagnostics-addressable by window id")
            .clone();
        assert_eq!(
            visible_member.visibility,
            crate::ecs::column_tabs_presentation::TabsMemberVisibility::Visible
        );
        assert!(visible_member.focus_switch_eligible);
        assert!(visible_member.effective_tabs_participant);

        harness.world().entity_mut(target).insert(visibility);
        harness.pump_frames(3);

        let diagnostics = harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::ColumnTabsDiagnostics>(
        );
        let member_present = diagnostics.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .columns
                .iter()
                .flat_map(|column| &column.items)
                .flat_map(|item| &item.members)
                .any(|member| member.window_id == Some(1))
        });
        assert!(
            !member_present,
            "the excluded member must not be a participant"
        );
        assert!(
            harness
                .world()
                .get::<crate::ecs::column_tabs_presentation::TabsOwned>(target)
                .is_none()
        );
        assert!(
            harness
                .world()
                .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
                .get(strip_entity, column)
                .is_none(),
            "selection must not retain the removed item identity"
        );
    }
}

#[test]
fn pinning_a_column_to_stack_clears_ownership_and_refuses_tabs_steps() {
    let (mut harness, strip_entity, entities, column, _items) = tabs_fixture();
    {
        let world = harness.world();
        let mut strip = world
            .get_mut::<crate::ecs::layout::LayoutStrip>(strip_entity)
            .expect("the fixture's strip still exists");
        assert!(
            strip
                .set_mode_override(column, Some(crate::column_tabs::ColumnMode::Stack))
                .expect("the column identity still exists"),
            "the fixture must actually pin the column"
        );
    }
    harness.pump_frames(3);
    let owned = harness
        .world()
        .query_filtered::<Entity, With<crate::ecs::column_tabs_presentation::TabsOwned>>()
        .iter(harness.world())
        .collect::<Vec<_>>();
    assert!(
        owned.is_empty(),
        "a column pinned to Stack must drop every TabsOwned marker"
    );
    let revision = harness
        .world()
        .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
        .revision();
    let focus_writes = harness.mock_state.focus_write_attempts();
    dispatch(
        &mut harness,
        [tabs_step(
            crate::commands::FocusStep::Next,
            spool_shared_types::commands::TabsCommandTarget::Focused,
        )],
    );
    harness.pump_frames(3);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::column_tabs_presentation::TabsSelectionState>()
            .revision(),
        revision,
        "a Stack column must not move its remembered Tabs selection"
    );
    assert!(harness.mock_state.take_focus_requests().is_empty());
    assert_eq!(harness.mock_state.focus_write_attempts(), focus_writes);
    harness.world().trigger(crate::ecs::RaiseWindow {
        entity: entities[0],
        with_strip: false,
    });
    harness.mock_state.take_raise_requests();
}
