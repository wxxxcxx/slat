//! State-only column edits. Native eligibility belongs to the effect committer.
use super::admission::Admission;
use super::{Action, Operation, ResizeAxis};
use crate::config::Config;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::{LayoutStrip, WidthIntent};
use crate::ecs::params::Windows;
use crate::ecs::{ActiveWorkspaceMarker, DockPosition};
use crate::manager::Display;
use bevy::prelude::*;
use spool_shared_types::commands::{ColumnWidth, SpaceLayoutOperation};

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct WidthEditPresentation<'w, 's> {
    visible: Query<
        'w,
        's,
        &'static crate::ecs::native_space::NativeSpace,
        With<crate::ecs::native_space::VisibleNativeSpaceMarker>,
    >,
    commands: Commands<'w, 's>,
}

impl WidthEditPresentation<'_, '_> {
    fn reveal(&mut self, space: u64, entity: Option<Entity>) {
        if self.visible.iter().any(|native| native.id == space)
            && let Some(entity) = entity
        {
            self.commands
                .entity(entity)
                .insert(crate::ecs::EnsureVisibleMarker);
        }
    }
}

/// `None` means this operation belongs to another domain (e.g. floating geometry).
#[allow(
    clippy::too_many_lines,
    reason = "one atomic admission path resolves both explicit column and window targets"
)]
pub(super) fn execute(
    In(action): In<Action>,
    windows: Windows,
    mut strips: Query<(
        &mut LayoutStrip,
        Option<&ChildOf>,
        Has<ActiveWorkspaceMarker>,
    )>,
    displays: Query<(&Display, Option<&DockPosition>)>,
    focus: Res<FocusCoordinator>,
    config: Res<Config>,
    mut presentation: WidthEditPresentation,
) -> Option<crate::errors::Result<()>> {
    let reject = |reason| Some(Err(crate::errors::Error::rejected(reason)));
    let (space, operation) = match action {
        Action::SpaceLayout {
            space_id,
            operation:
                op @ (SpaceLayoutOperation::SetWidth { .. } | SpaceLayoutOperation::Balance { .. }),
        } => (space_id, op),
        Action::TargetedWindow {
            window_id,
            operation:
                op @ (Operation::SetWidth(_)
                | Operation::Resize {
                    axis: ResizeAxis::Width,
                    ..
                }
                | Operation::CycleWidth
                | Operation::Maximize),
        } => {
            let entity = match Admission::window_any(&windows, window_id) {
                Ok(entity) => entity,
                Err(rejection) => return Some(Err(rejection.into())),
            };
            if windows
                .get_tracked(entity)
                .is_some_and(|(_, _, state)| state.is_floating())
            {
                return None;
            }
            let strip = match Admission::strip_containing_in(
                strips.iter().map(|(strip, _, _)| strip),
                entity,
            ) {
                Ok(strip) => strip,
                Err(rejection) => return Some(Err(rejection.into())),
            };
            if strip
                .index_of(entity)
                .is_ok_and(|index| Admission::column_transition_pending_in(&windows, strip, index))
            {
                return reject("layout_transition_pending");
            }
            let space = strip.id();
            let result = edit_window(entity, op, space, &mut strips, &displays, &config);
            if result.as_ref().is_some_and(Result::is_ok) {
                presentation.reveal(space, Some(entity));
            }
            return result;
        }
        _ => return None,
    };
    let strip_id = match Admission::space_scope_strip_in(
        strips.iter().map(|(strip, _, active)| (active, strip)),
        space,
    ) {
        Ok(strip) => strip.id(),
        Err(rejection) => return Some(Err(rejection.into())),
    };
    let Some((mut strip, _, _)) = strips
        .iter_mut()
        .find(|(strip, _, _)| strip.id() == strip_id)
    else {
        return reject("layout_not_found");
    };
    let ordinal = match operation {
        SpaceLayoutOperation::SetWidth { column, .. } => Some(column),
        SpaceLayoutOperation::Balance { reference_column } => reference_column,
        _ => unreachable!(),
    };
    // Two different questions, two different reads. "Which window does this
    // command act on" is requested-or-confirmed — the in-flight focus owns the
    // command, exactly as every other layout edit resolves it through
    // `command_entity`. "Which member represents the column" is confirmed-only:
    // the selected Tab answers the coordinator's confirmed focus (ticket 05).
    let target = super::command_entity(&windows, &focus);
    let focused = windows.focused().map(|(_, entity)| entity);
    let index = match ordinal {
        Some(ordinal) => match Admission::ordinal_index(ordinal) {
            Ok(index) => index,
            Err(rejection) => return Some(Err(rejection.into())),
        },
        None => match target.and_then(|entity| strip.index_of(entity).ok()) {
            Some(index) => index,
            None => return reject("no_focused_window"),
        },
    };
    if let Err(rejection) = Admission::ineligible_column(&strip, index) {
        return Some(Err(rejection.into()));
    }
    if strip
        .columns()
        .enumerate()
        .filter(|(i, _)| matches!(operation, SpaceLayoutOperation::Balance { .. }) || *i == index)
        .any(|(i, _)| Admission::column_transition_pending_in(&windows, &strip, i))
    {
        return reject("layout_transition_pending");
    }
    let Some(state) = strip.column_state(index) else {
        return reject("column_out_of_range");
    };
    let id = state.id;
    let width = match operation {
        SpaceLayoutOperation::SetWidth { width, .. } => match width {
            ColumnWidth::Inherit => WidthIntent::InheritConfig,
            ColumnWidth::Points(value) => WidthIntent::Absolute(value),
            ColumnWidth::Ratio(value) => WidthIntent::ViewportRatio(value),
        },
        SpaceLayoutOperation::Balance { .. } => match state.width {
            WidthIntent::InheritConfig => state.configured_width.unwrap_or_else(|| {
                WidthIntent::ViewportRatio(
                    config
                        .window_width_presets()
                        .first()
                        .copied()
                        .unwrap_or_else(Config::default_column_width),
                )
            }),
            explicit => explicit,
        },
        _ => unreachable!(),
    };
    let mut proposed = strip.clone();
    let result = if matches!(operation, SpaceLayoutOperation::Balance { .. }) {
        let ids = proposed
            .columns()
            .enumerate()
            .filter_map(|(index, _)| proposed.column_state(index).map(|s| s.id))
            .collect::<Vec<_>>();
        ids.into_iter()
            .try_for_each(|id| proposed.set_width_intent(id, width).map(|_| ()))
    } else {
        proposed.set_width_intent(id, width).map(|_| ())
    };
    Some(result.and_then(|()| {
        if !proposed.width_budget_is_valid() {
            return Err(crate::errors::Error::rejected("invalid_layout_geometry"));
        }
        *strip = proposed;
        // Reveal the confirmed focus's representative, not the command target:
        // an in-flight request must not advance the column's selected Tab.
        presentation.reveal(
            strip.id(),
            strip
                .get(index)
                .ok()
                .and_then(|column| column.representative(focused)),
        );
        Ok(())
    }))
}

fn edit_window(
    entity: Entity,
    operation: Operation,
    space: u64,
    strips: &mut Query<(
        &mut LayoutStrip,
        Option<&ChildOf>,
        Has<ActiveWorkspaceMarker>,
    )>,
    displays: &Query<(&Display, Option<&DockPosition>)>,
    config: &Config,
) -> Option<crate::errors::Result<()>> {
    let (mut strip, parent, _) = strips
        .iter_mut()
        .find(|(strip, _, _)| strip.id() == space)?;
    let index = strip.index_of(entity).ok()?;
    if let Err(rejection) = Admission::ineligible_column(&strip, index) {
        return Some(Err(rejection.into()));
    }
    let state = strip.column_state(index)?;
    let id = state.id;
    let width = match operation {
        Operation::SetWidth(ratio) => WidthIntent::ViewportRatio(ratio),
        Operation::Maximize => {
            let mut proposed = strip.clone();
            if state.restore_width.is_none()
                && let Err(error) = proposed.unstack(entity)
            {
                return Some(Err(error));
            }
            let Some(id) = proposed.column_id(entity) else {
                return Some(Err(crate::errors::Error::rejected("column_unavailable")));
            };
            return Some(proposed.toggle_full_width(id).and_then(|_| {
                if !proposed.width_budget_is_valid() {
                    return Err(crate::errors::Error::rejected("invalid_layout_geometry"));
                }
                *strip = proposed;
                Ok(())
            }));
        }
        Operation::Resize {
            axis: ResizeAxis::Width,
            ..
        }
        | Operation::CycleWidth => {
            let Some(viewport) = parent
                .and_then(|parent| displays.get(parent.parent()).ok())
                .and_then(|(display, dock)| display.checked_viewport(dock, config))
            else {
                return Some(Err(crate::errors::Error::rejected("viewport_unknown")));
            };
            let Ok(effective) = strip.effective_column_width(index) else {
                return Some(Err(crate::errors::Error::rejected("width_context_unknown")));
            };
            let effective_ratio = f64::from(effective.slot) / f64::from(viewport.width());
            let Some(ratio) = super::tiled_width_ratio(&operation, effective_ratio, config) else {
                return Some(Err(crate::errors::Error::rejected("invalid_width")));
            };
            let width = WidthIntent::ViewportRatio(ratio);
            let mut proposed = strip.clone();
            if let Err(error) = proposed.set_width_intent(id, width) {
                return Some(Err(error));
            }
            let next_effective = match proposed.effective_column_width(index) {
                Ok(width) => width.slot,
                Err(_) => {
                    return Some(Err(crate::errors::Error::rejected(
                        "invalid_width_geometry",
                    )));
                }
            };
            if matches!(
                operation,
                Operation::Resize {
                    axis: ResizeAxis::Width,
                    ..
                }
            ) && next_effective == effective.slot
            {
                return Some(Ok(()));
            }
            if !proposed.width_budget_is_valid() {
                return Some(Err(crate::errors::Error::rejected(
                    "invalid_layout_geometry",
                )));
            }
            *strip = proposed;
            return Some(Ok(()));
        }
        _ => return None,
    };
    let mut proposed = strip.clone();
    Some(proposed.set_width_intent(id, width).and_then(|_| {
        if !proposed.width_budget_is_valid() {
            return Err(crate::errors::Error::rejected("invalid_layout_geometry"));
        }
        *strip = proposed;
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::ResizeDirection;
    use crate::config::MainOptions;
    use crate::ecs::layout::WidthConstraint;
    use crate::ecs::{EnsureVisibleMarker, SpawnCommandsExt, WindowVisibility};
    use crate::events::Event;
    use crate::platform::WorkspaceId;
    use crate::tests::{
        TEST_DISPLAY_HEIGHT, TEST_DISPLAY_ID, TEST_DISPLAY_WIDTH, TEST_WORKSPACE_ID, TestHarness,
        find_window_entity,
    };
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn balance_copies_reference_configuration_without_baking_in_constraints() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(10);
        let space = {
            let world = harness.world();
            let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
            let first = strip.column_state(0).unwrap().id;
            let second = strip.column_state(1).unwrap().id;
            strip
                .set_width_intent(first, WidthIntent::InheritConfig)
                .unwrap();
            strip
                .set_width_intent(second, WidthIntent::InheritConfig)
                .unwrap();
            strip
                .set_column_default(first, Some(WidthIntent::ViewportRatio(0.75)))
                .unwrap();
            strip
                .set_column_default(second, Some(WidthIntent::ViewportRatio(0.25)))
                .unwrap();
            strip
                .set_column_constraints(
                    first,
                    vec![WidthConstraint::Interval {
                        min: 1000.0,
                        max: 1200.0,
                    }],
                )
                .unwrap();
            assert_eq!(strip.effective_column_width(0).unwrap().slot, 1000);
            assert_eq!(strip.effective_column_width(1).unwrap().slot, 256);
            strip.id()
        };
        harness
            .world()
            .run_system_cached_with(
                execute,
                Action::SpaceLayout {
                    space_id: Some(space),
                    operation: SpaceLayoutOperation::Balance {
                        reference_column: Some(1),
                    },
                },
            )
            .unwrap()
            .unwrap()
            .unwrap();
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        for state in strip.column_states() {
            assert_eq!(state.width, WidthIntent::ViewportRatio(0.75));
            assert_eq!(state.intent_revision, 2);
        }
        assert_eq!(strip.effective_column_width(0).unwrap().slot, 1000);
        assert_eq!(strip.effective_column_width(1).unwrap().slot, 768);
    }

    fn run_width_operation(
        harness: &mut TestHarness,
        window_id: i32,
        operation: Operation,
    ) -> crate::errors::Result<()> {
        harness
            .world()
            .run_system_cached_with(
                execute,
                Action::TargetedWindow {
                    window_id,
                    operation,
                },
            )
            .unwrap()
            .unwrap()
    }

    fn single_column(harness: &mut TestHarness) -> (WidthIntent, u64, i32) {
        let world = harness.world();
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        (
            strip.column_state(0).unwrap().width,
            strip.column_state(0).unwrap().intent_revision,
            strip.effective_column_width(0).unwrap().slot,
        )
    }

    #[test]
    fn width_steps_clamp_at_viewport_edges_without_wrapping() {
        for (start, operation, expected) in [
            (0.94, ResizeDirection::Grow, WidthIntent::ViewportRatio(1.0)),
            (1.0, ResizeDirection::Grow, WidthIntent::ViewportRatio(1.0)),
            (1.5, ResizeDirection::Grow, WidthIntent::ViewportRatio(1.5)),
            (
                0.30,
                ResizeDirection::Shrink,
                WidthIntent::ViewportRatio(0.25),
            ),
            (
                0.25,
                ResizeDirection::Shrink,
                WidthIntent::ViewportRatio(0.25),
            ),
        ] {
            let options = MainOptions {
                window_width_presets: vec![0.25, 0.5, 1.0, 1.5],
                ..Default::default()
            };
            let mut harness = TestHarness::new()
                .with_config((options, Vec::new()).into())
                .with_windows(1);
            harness.pump_frames(10);
            let entity = find_window_entity(0, harness.world());
            {
                let world = harness.world();
                let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
                let id = strip.column_id(entity).unwrap();
                strip
                    .set_width_intent(id, WidthIntent::ViewportRatio(start))
                    .unwrap();
            }
            let before = single_column(&mut harness);
            run_width_operation(
                &mut harness,
                0,
                Operation::Resize {
                    axis: ResizeAxis::Width,
                    direction: operation,
                },
            )
            .unwrap();
            let after = single_column(&mut harness);
            assert_eq!(after.0, expected, "start={start}, direction={operation:?}");
            if expected == before.0 {
                assert_eq!(after.1, before.1, "clamped no-op must not advance intent");
            } else {
                assert_eq!(after.1, before.1 + 1);
            }
        }
    }

    #[test]
    fn shrink_below_the_minimum_preset_is_a_noop() {
        let options = MainOptions {
            window_width_presets: vec![0.5, 1.0],
            ..Default::default()
        };
        let mut harness = TestHarness::new()
            .with_config((options, Vec::new()).into())
            .with_windows(1);
        harness.pump_frames(10);
        let entity = find_window_entity(0, harness.world());
        {
            let world = harness.world();
            let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::ViewportRatio(0.3))
                .unwrap();
        }
        let before = single_column(&mut harness);
        run_width_operation(
            &mut harness,
            0,
            Operation::Resize {
                axis: ResizeAxis::Width,
                direction: ResizeDirection::Shrink,
            },
        )
        .unwrap();
        let after = single_column(&mut harness);
        assert_eq!(after.0, before.0);
        assert_eq!(after.1, before.1);
        assert_eq!(after.2, before.2);
    }

    #[test]
    fn cycle_uses_effective_ratio_order_wrap_and_explicit_oversize() {
        let options = MainOptions {
            window_width_presets: vec![0.25, 0.5, 0.75, 1.5, 2.0],
            ..Default::default()
        };
        let mut harness = TestHarness::new()
            .with_config((options, Vec::new()).into())
            .with_windows(1);
        harness.pump_frames(10);
        let entity = find_window_entity(0, harness.world());
        for (start, expected) in [
            (0.25, 0.5),
            (0.5, 0.75),
            (0.75, 1.5),
            (1.5, 2.0),
            (2.0, 0.25),
        ] {
            {
                let world = harness.world();
                let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
                let id = strip.column_id(entity).unwrap();
                strip
                    .set_width_intent(id, WidthIntent::ViewportRatio(start))
                    .unwrap();
            }
            run_width_operation(&mut harness, 0, Operation::CycleWidth).unwrap();
            assert_eq!(
                single_column(&mut harness).0,
                WidthIntent::ViewportRatio(expected),
                "cycle from {start}"
            );
        }
    }

    #[test]
    fn width_steps_use_effective_ratio_and_never_advance_against_a_constraint() {
        for (constraint, direction, expected) in [
            (
                WidthConstraint::Interval {
                    min: 100.0,
                    max: 600.0,
                },
                ResizeDirection::Grow,
                WidthIntent::ViewportRatio(0.6),
            ),
            (
                WidthConstraint::Interval {
                    min: 700.0,
                    max: 900.0,
                },
                ResizeDirection::Shrink,
                WidthIntent::ViewportRatio(0.5),
            ),
        ] {
            let mut harness = TestHarness::new().with_windows(1);
            harness.pump_frames(10);
            let entity = find_window_entity(0, harness.world());
            {
                let world = harness.world();
                let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
                let id = strip.column_id(entity).unwrap();
                strip
                    .set_width_intent(id, WidthIntent::ViewportRatio(0.5))
                    .unwrap();
                strip.set_column_constraints(id, vec![constraint]).unwrap();
            }
            let before = single_column(&mut harness);
            run_width_operation(
                &mut harness,
                0,
                Operation::Resize {
                    axis: ResizeAxis::Width,
                    direction,
                },
            )
            .unwrap();
            let after = single_column(&mut harness);
            assert_eq!(after.0, expected, "constraint={constraint:?}");
            if expected != before.0 {
                assert_eq!(after.1, before.1 + 1);
            }
            run_width_operation(
                &mut harness,
                0,
                Operation::Resize {
                    axis: ResizeAxis::Width,
                    direction,
                },
            )
            .unwrap();
            let repeated = single_column(&mut harness);
            assert_eq!(
                repeated.2, after.2,
                "effective width stays at the constraint"
            );
            assert_eq!(
                repeated.1, after.1,
                "a step that cannot change effective width must not advance intent"
            );
        }
    }

    fn entity(harness: &mut TestHarness, id: i32) -> Entity {
        find_window_entity(id, harness.world())
    }

    fn confirmed(harness: &mut TestHarness) -> Option<Entity> {
        harness
            .world()
            .resource::<FocusCoordinator>()
            .snapshot()
            .confirmed_entity()
    }

    fn requested(harness: &mut TestHarness) -> Option<Entity> {
        harness
            .world()
            .resource::<FocusCoordinator>()
            .snapshot()
            .requested_entity()
    }

    fn focus_read(harness: &mut TestHarness) -> Option<Entity> {
        harness
            .world()
            .run_system_once(|windows: Windows| windows.focused().map(|(_, entity)| entity))
            .unwrap()
    }

    fn active_space(harness: &mut TestHarness) -> WorkspaceId {
        let world = harness.world();
        world
            .query_filtered::<&LayoutStrip, With<ActiveWorkspaceMarker>>()
            .single(world)
            .unwrap()
            .id()
    }

    fn widths_in(harness: &mut TestHarness, space: WorkspaceId) -> Vec<WidthIntent> {
        let world = harness.world();
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .find(|strip| strip.id() == space)
            .unwrap()
            .column_states()
            .map(|state| state.width)
            .collect()
    }

    fn revision_in(harness: &mut TestHarness, space: WorkspaceId) -> u64 {
        let world = harness.world();
        world
            .query::<&LayoutStrip>()
            .iter(world)
            .find(|strip| strip.id() == space)
            .unwrap()
            .structure_revision()
    }

    fn set_column_width(
        harness: &mut TestHarness,
        space: WorkspaceId,
        index: usize,
        width: WidthIntent,
    ) {
        let world = harness.world();
        let mut strip = world
            .query::<&mut LayoutStrip>()
            .iter_mut(world)
            .find(|strip| strip.id() == space)
            .unwrap();
        let id = strip.column_state(index).unwrap().id;
        strip.set_width_intent(id, width).unwrap();
    }

    /// A focus request whose native submission fails stays awaited: the
    /// coordinator keeps it as the command target while the confirmed focus
    /// stays put. That is the divergence — requested here, confirmed elsewhere —
    /// these tests lock.
    fn request_in_flight(harness: &mut TestHarness, entity: Entity) {
        harness.mock_state.fail_focus_requests(true);
        harness
            .world()
            .run_system_once(move |mut commands: Commands| {
                commands.focus_entity(entity, true);
            })
            .unwrap();
        harness.pump_frames(5);
    }

    fn balance() -> Action {
        Action::SpaceLayout {
            space_id: None,
            operation: SpaceLayoutOperation::Balance {
                reference_column: None,
            },
        }
    }

    fn run_balance(harness: &mut TestHarness) -> crate::errors::Result<()> {
        harness
            .world()
            .run_system_cached_with(execute, balance())
            .unwrap()
            .unwrap()
    }

    fn dispatch(harness: &mut TestHarness, action: Action) {
        harness
            .world()
            .write_message(Event::action_requested(action));
        harness.world().run_schedule(PreUpdate);
    }

    /// AC-1 (discriminating): with a focus request in flight for `win1`, the
    /// implicit column of `Balance{None}` is the requested window's column, so
    /// every column takes that column's width. The old confirmed-only read
    /// referenced `win0`'s column (`Absolute(700)`) and would fail here.
    #[test]
    fn balance_targets_the_in_flight_focus_column() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(30);
        let a = entity(&mut harness, 0);
        let b = entity(&mut harness, 1);
        assert_eq!(
            confirmed(&mut harness),
            Some(a),
            "precondition: win0 confirmed"
        );
        let space = active_space(&mut harness);
        set_column_width(&mut harness, space, 0, WidthIntent::Absolute(700.0));
        set_column_width(&mut harness, space, 1, WidthIntent::ViewportRatio(0.25));

        request_in_flight(&mut harness, b);
        assert_eq!(
            requested(&mut harness),
            Some(b),
            "precondition: win1 requested"
        );
        assert_eq!(
            focus_read(&mut harness),
            Some(a),
            "precondition: confirmed read is win0"
        );

        let outcome = run_balance(&mut harness);
        assert!(outcome.is_ok(), "balance must succeed: {outcome:?}");
        assert_eq!(
            widths_in(&mut harness, space),
            vec![
                WidthIntent::ViewportRatio(0.25),
                WidthIntent::ViewportRatio(0.25),
            ],
            "balance copies the requested window's column width into every column"
        );
        assert_eq!(
            confirmed(&mut harness),
            Some(a),
            "the command must not confirm the in-flight request"
        );
    }

    /// AC-2 (discriminating, ticket contract): a targeted width edit and the
    /// implicit equalize resolve the same in-flight focus, so both land on the
    /// requested window's column.
    #[test]
    fn targeted_edit_and_balance_share_the_in_flight_column() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(30);
        let space = active_space(&mut harness);
        set_column_width(&mut harness, space, 0, WidthIntent::Absolute(700.0));
        set_column_width(&mut harness, space, 1, WidthIntent::ViewportRatio(0.25));
        let b = entity(&mut harness, 1);
        request_in_flight(&mut harness, b);
        assert_eq!(requested(&mut harness), Some(b));

        // A targeted edit goes through `resolve_default`, which already resolves
        // requested-or-confirmed.
        dispatch(&mut harness, Action::Window(Operation::SetWidth(0.6)));
        assert_eq!(
            widths_in(&mut harness, space)[1],
            WidthIntent::ViewportRatio(0.6),
            "the targeted edit must land on the in-flight request's column"
        );

        let outcome = run_balance(&mut harness);
        assert!(outcome.is_ok(), "balance must succeed: {outcome:?}");
        assert_eq!(
            widths_in(&mut harness, space),
            vec![
                WidthIntent::ViewportRatio(0.6),
                WidthIntent::ViewportRatio(0.6),
            ],
            "balance must follow the targeted edit onto the same column"
        );
    }

    /// AC-3 (discriminating, both directions): the implicit column is the
    /// requested Tab's column, but the revealed representative is the confirmed
    /// focus's column member — an in-flight request must not select itself.
    #[test]
    fn balance_reveals_the_confirmed_representative() {
        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(30);
        let a = entity(&mut harness, 0);
        let c = entity(&mut harness, 1);
        let d = entity(&mut harness, 2);
        assert_eq!(confirmed(&mut harness), Some(a));
        let space = active_space(&mut harness);
        {
            let world = harness.world();
            let mut strip = world
                .query::<&mut LayoutStrip>()
                .iter_mut(world)
                .find(|strip| strip.id() == space)
                .unwrap();
            strip.append_tab_group(&[c, d]);
            let second = strip.column_state(1).unwrap().id;
            strip
                .set_width_intent(second, WidthIntent::ViewportRatio(0.4))
                .unwrap();
        }
        harness.pump_frames(2);
        {
            let world = harness.world();
            let strip = world.query::<&LayoutStrip>().single(world).unwrap();
            assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![a]]);
            assert_eq!(strip.get(1).unwrap().member_groups(), vec![vec![c, d]]);
        }

        request_in_flight(&mut harness, d);
        assert_eq!(requested(&mut harness), Some(d));
        assert_eq!(focus_read(&mut harness), Some(a));

        let outcome = run_balance(&mut harness);
        assert!(outcome.is_ok(), "balance must succeed: {outcome:?}");
        assert_eq!(
            widths_in(&mut harness, space),
            vec![
                WidthIntent::ViewportRatio(0.4),
                WidthIntent::ViewportRatio(0.4),
            ],
            "the requested Tab's column width must be the reference"
        );
        assert!(
            harness.world().get::<EnsureVisibleMarker>(c).is_some(),
            "the confirmed focus's column representative (c) must be revealed"
        );
        assert!(
            harness.world().get::<EnsureVisibleMarker>(d).is_none(),
            "the in-flight request (d) must not reveal itself"
        );
    }

    /// AC-4 (lock): an explicit ordinal resolves its column without reading
    /// focus, so an in-flight request does not shift the target.
    #[test]
    fn explicit_ordinal_ignores_the_in_flight_request() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(30);
        let space = active_space(&mut harness);
        set_column_width(&mut harness, space, 0, WidthIntent::Absolute(700.0));
        set_column_width(&mut harness, space, 1, WidthIntent::ViewportRatio(0.25));
        let b = entity(&mut harness, 1);
        request_in_flight(&mut harness, b);

        let outcome = harness
            .world()
            .run_system_cached_with(
                execute,
                Action::SpaceLayout {
                    space_id: None,
                    operation: SpaceLayoutOperation::SetWidth {
                        column: 2,
                        width: ColumnWidth::Points(500.0),
                    },
                },
            )
            .unwrap()
            .unwrap();
        assert!(outcome.is_ok(), "set-width must succeed: {outcome:?}");
        assert_eq!(
            widths_in(&mut harness, space),
            vec![WidthIntent::Absolute(700.0), WidthIntent::Absolute(500.0)],
            "only the explicitly addressed column changes"
        );
    }

    #[test]
    fn column_width_command_on_merged_stack_preserves_new_intent_and_exact_ordinal() {
        use crate::ecs::layout::WidthConstraint;

        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(30);
        let space = active_space(&mut harness);
        let b = entity(&mut harness, 1);
        {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.id() == space)
                .expect("active strip");
            strip.stack(b).unwrap();
        }
        set_column_width(&mut harness, space, 1, WidthIntent::Absolute(300.0));
        let target_id = {
            let world = harness.world();
            let mut strips = world.query::<&mut LayoutStrip>();
            let mut strip = strips
                .iter_mut(world)
                .find(|strip| strip.id() == space)
                .unwrap();
            let id = strip.column_state(0).unwrap().id;
            strip
                .set_column_constraints(
                    id,
                    vec![WidthConstraint::Interval {
                        min: 308.0,
                        max: 528.0,
                    }],
                )
                .unwrap();
            id
        };
        let before = {
            let world = harness.world();
            let strip = world
                .query::<&LayoutStrip>()
                .iter(world)
                .find(|strip| strip.id() == space)
                .unwrap();
            (
                strip.column_state(0).unwrap().intent_revision,
                strip.column_state(1).unwrap().intent_revision,
            )
        };

        let outcome = harness
            .world()
            .run_system_cached_with(
                execute,
                Action::SpaceLayout {
                    space_id: None,
                    operation: SpaceLayoutOperation::SetWidth {
                        column: 1,
                        width: ColumnWidth::Points(2000.0),
                    },
                },
            )
            .unwrap()
            .unwrap();

        assert!(outcome.is_ok(), "set-width must succeed: {outcome:?}");
        let world = harness.world();
        let strip = world
            .query::<&LayoutStrip>()
            .iter(world)
            .find(|strip| strip.id() == space)
            .unwrap();
        assert_eq!(
            strip.column_state(0).unwrap().width,
            WidthIntent::Absolute(2000.0)
        );
        assert_eq!(
            strip.column_state(1).unwrap().width,
            WidthIntent::Absolute(300.0)
        );
        assert_eq!(strip.column_state(0).unwrap().intent_revision, before.0 + 1);
        assert_eq!(strip.column_state(1).unwrap().intent_revision, before.1);
        assert_eq!(strip.column_state(0).unwrap().id, target_id);
        assert_eq!(strip.effective_column_width(0).unwrap().slot, 528);
    }

    /// AC-5 (discriminating): a request whose target is withdrawn is refused
    /// rather than redirected to the previously confirmed window.
    #[test]
    fn a_withdrawn_in_flight_target_is_refused() {
        let mut harness = TestHarness::new().with_windows(2);
        harness.pump_frames(30);
        let a = entity(&mut harness, 0);
        let b = entity(&mut harness, 1);
        harness.mock_state.focus_window(1);
        harness.pump_frames(10);
        let space = active_space(&mut harness);
        assert_eq!(
            confirmed(&mut harness),
            Some(b),
            "precondition: win1 confirmed"
        );
        set_column_width(&mut harness, space, 0, WidthIntent::Absolute(700.0));
        set_column_width(&mut harness, space, 1, WidthIntent::ViewportRatio(0.25));

        // Park a request for the withdrawn window the way `native_focus` does.
        harness
            .world()
            .entity_mut(a)
            .insert(WindowVisibility::Minimized);
        harness.pump_frames(3);
        harness
            .world()
            .run_system_once(move |mut commands: Commands| {
                commands.restore_focus_entity(a, true);
            })
            .unwrap();
        harness.pump_frames(3);
        harness.mock_state.take_focus_requests();
        assert_eq!(
            requested(&mut harness),
            Some(a),
            "precondition: win0 parked"
        );
        assert_eq!(focus_read(&mut harness), Some(b));

        let before = (
            widths_in(&mut harness, space),
            revision_in(&mut harness, space),
        );
        let outcome = run_balance(&mut harness);
        assert_eq!(
            outcome.unwrap_err().admission_code(),
            "no_focused_window",
            "the command must be refused, not redirected"
        );
        assert_eq!(
            (
                widths_in(&mut harness, space),
                revision_in(&mut harness, space)
            ),
            before,
            "the strip must be untouched"
        );
        assert!(
            harness.world().get::<EnsureVisibleMarker>(a).is_none()
                && harness.world().get::<EnsureVisibleMarker>(b).is_none(),
            "a refused command must not reveal anything"
        );
    }

    /// AC-6 (discriminating): an in-flight request in another Space does not
    /// hijack this Space's implicit column; it resolves to a window outside the
    /// edited strip and is refused, with no fallback to the confirmed window.
    #[test]
    fn an_in_flight_request_in_another_space_is_refused() {
        const TARGET: WorkspaceId = TEST_WORKSPACE_ID + 1;
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
                vec![TEST_WORKSPACE_ID, TARGET],
            )
            .with_windows(2)
            .with_workspace_window(2, TARGET, |_| {});
        harness.pump_frames(30);
        harness.mock_state.take_focus_requests();
        let a = entity(&mut harness, 0);
        let other = entity(&mut harness, 2);
        assert_eq!(confirmed(&mut harness), Some(a));
        let space = active_space(&mut harness);
        assert_eq!(space, TEST_WORKSPACE_ID);
        set_column_width(&mut harness, space, 0, WidthIntent::Absolute(700.0));
        set_column_width(&mut harness, space, 1, WidthIntent::ViewportRatio(0.25));

        request_in_flight(&mut harness, other);
        assert_eq!(requested(&mut harness), Some(other));
        assert_eq!(focus_read(&mut harness), Some(a));

        let before = (
            widths_in(&mut harness, space),
            revision_in(&mut harness, space),
        );
        let outcome = run_balance(&mut harness);
        assert_eq!(outcome.unwrap_err().admission_code(), "no_focused_window");
        assert_eq!(
            (
                widths_in(&mut harness, space),
                revision_in(&mut harness, space)
            ),
            before,
            "the confirming Space's strip must not be edited"
        );
    }

    /// AC-7 (lock): no focus at all still refuses with the same code.
    #[test]
    fn balance_without_any_focus_is_refused() {
        let mut harness = TestHarness::new().with_windows(1).without_focused_window();
        harness.pump_frames(30);
        assert_eq!(requested(&mut harness), None);
        assert_eq!(focus_read(&mut harness), None);
        let outcome = run_balance(&mut harness);
        assert_eq!(outcome.unwrap_err().admission_code(), "no_focused_window");
    }

    /// AC-8 (lock, regression guard): an explicit edit to a background Space is
    /// unaffected by focus reads.
    #[test]
    fn explicit_edit_of_a_background_space_is_unaffected() {
        const TARGET: WorkspaceId = TEST_WORKSPACE_ID + 1;
        let mut harness = TestHarness::new()
            .with_display(
                TEST_DISPLAY_ID,
                IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
                vec![TEST_WORKSPACE_ID, TARGET],
            )
            .with_windows(1)
            .with_workspace_window(1, TARGET, |_| {})
            .with_workspace_window(2, TARGET, |_| {});
        harness.pump_frames(30);
        harness.mock_state.take_focus_requests();
        let active = active_space(&mut harness);
        assert_eq!(active, TEST_WORKSPACE_ID);
        let before_target = widths_in(&mut harness, TARGET);
        assert_eq!(before_target.len(), 2);
        let before_active = widths_in(&mut harness, active);

        // `column` is a one-based ordinal, so `column: 1` addresses index 0.
        let outcome = harness
            .world()
            .run_system_cached_with(
                execute,
                Action::SpaceLayout {
                    space_id: Some(TARGET),
                    operation: SpaceLayoutOperation::SetWidth {
                        column: 1,
                        width: ColumnWidth::Points(500.0),
                    },
                },
            )
            .unwrap()
            .unwrap();
        assert!(outcome.is_ok(), "background edit must succeed: {outcome:?}");
        let after_target = widths_in(&mut harness, TARGET);
        assert_eq!(
            after_target[0],
            WidthIntent::Absolute(500.0),
            "the explicitly addressed background column changes"
        );
        assert_eq!(
            after_target[1], before_target[1],
            "the other background column is untouched"
        );
        assert_eq!(
            widths_in(&mut harness, active),
            before_active,
            "the visible Space's strip is untouched"
        );
    }
}
