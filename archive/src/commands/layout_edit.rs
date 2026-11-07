//! Arrangement and stack-height intent, independent of native effect eligibility.
use super::admission::{Admission, Rejection};
use super::{Action, Operation, ResizeAxis, ResizeDirection};
use crate::config::Config;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::params::Windows;
use crate::ecs::topology::NativeTopology;
use crate::ecs::{ActiveWorkspaceMarker, DockPosition, SpawnCommandsExt};
use crate::manager::Display;
use bevy::prelude::*;
use spool_shared_types::commands::SpaceLayoutOperation;

/// `None` delegates floating geometry or an explicitly visible display-edge move.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one state admission boundary resolves complete affected cohorts before atomic mutation"
)]
pub(super) fn execute(
    In(action): In<Action>,
    windows: Windows,
    mut strips: Query<(
        Entity,
        &mut LayoutStrip,
        Option<&ChildOf>,
        Has<ActiveWorkspaceMarker>,
    )>,
    displays: Query<(&Display, Option<&DockPosition>)>,
    topology: Res<NativeTopology>,
    focus: Res<FocusCoordinator>,
    config: Res<Config>,
    mut commands: Commands,
) -> Option<crate::errors::Result<()>> {
    let reject = |reason| Some(Err(crate::errors::Error::rejected(reason)));
    let focused = windows.focused().map(|(_, entity)| entity);
    let (space, entity, operation) = match action {
        Action::SpaceLayout {
            space_id,
            operation: SpaceLayoutOperation::Equalize { column },
        } => {
            let strip = match Admission::space_scope_strip_in(
                strips.iter().map(|(_, strip, _, active)| (active, strip)),
                space_id,
            ) {
                Ok(strip) => strip,
                Err(rejection) => return Some(Err(rejection.into())),
            };
            let entity = if let Some(ordinal) = column {
                let index = match Admission::column_index(strip, ordinal) {
                    Ok(index) => index,
                    Err(rejection) => return Some(Err(rejection.into())),
                };
                match Admission::column_leader(strip, index, focused) {
                    Ok(entity) => entity,
                    Err(rejection) => return Some(Err(rejection.into())),
                }
            } else {
                let Some(entity) = super::command_entity(&windows, &focus) else {
                    return Some(Err(Rejection::NoFocusedWindow.into()));
                };
                if !strip.contains(entity) {
                    return Some(Err(Rejection::FocusedWindowOutsideSpace.into()));
                }
                entity
            };
            (strip.id(), entity, Operation::Equalize)
        }
        Action::TargetedWindow {
            window_id,
            operation:
                operation @ (Operation::Move(_)
                | Operation::ToggleStack
                | Operation::Equalize
                | Operation::Resize {
                    axis: ResizeAxis::Height,
                    ..
                }),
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
                strips.iter().map(|(_, strip, _, _)| strip),
                entity,
            ) {
                Ok(strip) => strip,
                Err(rejection) => return Some(Err(rejection.into())),
            };
            (strip.id(), entity, operation)
        }
        _ => return None,
    };
    let (_, mut strip, parent, _) = strips
        .iter_mut()
        .find(|(_, strip, _, _)| strip.id() == space)?;
    let Ok(index) = strip.index_of(entity) else {
        return reject("layout_membership_unresolved");
    };
    if let Err(rejection) = Admission::ineligible_column(&strip, index) {
        return Some(Err(rejection.into()));
    }
    let visible = topology.visible_display_for_space(space).is_some();
    let mut affected = vec![index];
    let destination = if let Operation::Move(direction) = &operation {
        let destination = super::get_window_in_direction(direction, entity, &strip, focused);
        if let Some(other) = destination {
            let Ok(other_index) = strip.index_of(other) else {
                return reject("layout_membership_unresolved");
            };
            affected = (index.min(other_index)..=index.max(other_index)).collect();
        }
        destination
    } else {
        if matches!(operation, Operation::ToggleStack)
            && strip.get(index).is_ok_and(|column| column.len() < 2)
            && index > 0
        {
            affected.push(index - 1);
        }
        None
    };
    for index in affected {
        if let Err(rejection) = Admission::eligible_column_in(&windows, &strip, index) {
            return Some(Err(rejection.into()));
        }
    }
    if let Operation::Move(direction) = &operation
        && destination.is_none()
    {
        // Only a currently visible/native-eligible endpoint may enter the existing
        // cross-display effect workflow. Hidden edits never activate anything.
        if visible
            && super::DisplayTarget::from_direction(direction).is_some()
            && windows
                .get_tracked(entity)
                .is_some_and(|(_, _, state)| state.is_visible())
        {
            return None;
        }
        return Some(Ok(()));
    }
    let mut proposed = strip.clone();
    let result = match &operation {
        Operation::Move(_) => {
            let other = destination.expect("move destination resolved above");
            let other_index = proposed.index_of(other).expect("validated destination");
            match index.cmp(&other_index) {
                std::cmp::Ordering::Equal => {
                    proposed.edit_column(index, |column| {
                        if let (Some(a), Some(b)) =
                            (column.position_of(entity), column.position_of(other))
                        {
                            column.swap_items(a, b);
                        }
                    });
                }
                std::cmp::Ordering::Less => {
                    for index in index..other_index {
                        proposed.swap(index, index + 1);
                    }
                }
                std::cmp::Ordering::Greater => {
                    for index in (other_index..index).rev() {
                        proposed.swap(index, index + 1);
                    }
                }
            }
            Ok(())
        }
        Operation::ToggleStack => if proposed.get(index).is_ok_and(|column| column.len() > 1) {
            proposed.unstack(entity)
        } else {
            proposed.stack(entity)
        }
        .map(|_| ()),
        Operation::Equalize => proposed.equalize_heights(entity).map(|_| ()),
        Operation::Resize {
            axis: ResizeAxis::Height,
            direction,
        } => {
            let viewport = parent
                .and_then(|parent| displays.get(parent.parent()).ok())
                .and_then(|(display, dock)| display.checked_viewport(dock, &config))
                .map(|bounds| bounds.height());
            let Some(viewport) = viewport else {
                return Some(Err(crate::errors::Error::rejected("viewport_unknown")));
            };
            let delta = config.window_resize_step()
                * f64::from(viewport)
                * if *direction == ResizeDirection::Grow {
                    1.0
                } else {
                    -1.0
                };
            proposed
                .resize_height(entity, delta, Some(viewport))
                .map(|_| ())
        }
        _ => unreachable!("state-only operations matched above"),
    };
    Some(result.and_then(|()| {
        if !proposed.width_budget_is_valid() {
            return Err(crate::errors::Error::rejected("invalid_layout_geometry"));
        }
        if proposed.structure_revision() == strip.structure_revision()
            && proposed.height_context(entity) == strip.height_context(entity)
        {
            return Ok(());
        }
        *strip = proposed;
        if matches!(operation, Operation::ToggleStack) {
            commands
                .entity(entity)
                .remove::<crate::ecs::FullWidthMarker>();
        }
        if visible {
            if matches!(operation, Operation::Move(_)) {
                commands.ensure_visible(entity);
            } else {
                commands.reshuffle_around(entity);
            }
        }
        Ok(())
    }))
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::commands::Direction;
    use crate::ecs::FocusedMarker;
    use crate::tests::{TestHarness, find_window_entity};

    /// Each column as the ordered list of its member entities.
    fn strip_shape(world: &mut World) -> Vec<Vec<Entity>> {
        let strip = world.query::<&LayoutStrip>().single(world).unwrap();
        strip
            .columns()
            .map(|column| column.window_iter().collect::<Vec<_>>())
            .collect()
    }

    /// Puts the focus marker on exactly `target`, without running the schedule
    /// (so the projection does not also re-sync the remembered tab order).
    fn set_only_focused(world: &mut World, target: Entity) {
        let holders = world
            .query_filtered::<Entity, With<FocusedMarker>>()
            .iter(world)
            .collect::<Vec<_>>();
        for holder in holders {
            world.entity_mut(holder).remove::<FocusedMarker>();
        }
        world.entity_mut(target).insert(FocusedMarker);
    }

    /// AC-9(f): `Move East` onto a `NativeTabs` column resolves its destination as a
    /// column, not a member: whether the focus is outside that column or on one
    /// of its members, the destination entity differs but lands in the same
    /// column, so the resulting strip is identical. The focus pass-through the
    /// spec adds at `layout_edit.rs`/`admission.rs` is behaviour-neutral.
    #[test]
    fn move_east_onto_native_tabs_is_neutral_to_where_the_focus_is() {
        let mut harness = TestHarness::new().with_windows(3);
        harness.pump_frames(30);
        let a = find_window_entity(0, harness.world());
        let b = find_window_entity(1, harness.world());
        let c = find_window_entity(2, harness.world());

        // Build `[Single(c), NativeTabs([a, b])]` so East from the source column lands
        // on the tab group.
        {
            let world = harness.world();
            let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
            strip.swap(0, 2);
            strip.append_tab_group(&[a, b]);
            assert_eq!(strip.len(), 2);
            assert_eq!(strip.get(0).unwrap().member_groups(), vec![vec![c]]);
            assert_eq!(strip.get(1).unwrap().member_groups(), vec![vec![a, b]]);
        }

        let pristine = {
            let world = harness.world();
            world.query::<&LayoutStrip>().single(world).unwrap().clone()
        };
        let before = strip_shape(harness.world());

        // The two focus readings really do name different destination entities;
        // both belong to the same (tab) column.
        {
            let world = harness.world();
            let strip = world.query::<&LayoutStrip>().single(world).unwrap();
            let outside_dest = strip.right_neighbour(c, Some(c));
            let member_dest = strip.right_neighbour(c, Some(b));
            assert_eq!(outside_dest, Some(a), "focus outside the column names A");
            assert_eq!(member_dest, Some(b), "focus on a member names B");
            assert_ne!(outside_dest, member_dest);
            assert_eq!(
                strip.index_of(a).unwrap(),
                strip.index_of(b).unwrap(),
                "both representatives live in the same column"
            );
        }

        let move_east = || Action::TargetedWindow {
            window_id: 2,
            operation: Operation::Move(Direction::East),
        };

        // Focus outside the tab column.
        set_only_focused(harness.world(), c);
        let outside = {
            let result = harness
                .world()
                .run_system_once_with(execute, move_east())
                .unwrap();
            assert!(matches!(result, Some(Ok(()))), "the move must be admitted");
            strip_shape(harness.world())
        };

        // Restore the pre-move strip and re-run with a member of the tab column
        // focused.
        {
            let world = harness.world();
            let mut strip = world.query::<&mut LayoutStrip>().single_mut(world).unwrap();
            *strip = pristine;
        }
        set_only_focused(harness.world(), b);
        let member = {
            let result = harness
                .world()
                .run_system_once_with(execute, move_east())
                .unwrap();
            assert!(matches!(result, Some(Ok(()))), "the move must be admitted");
            strip_shape(harness.world())
        };

        assert_ne!(before, outside, "the move must actually change the strip");
        assert_eq!(
            outside, member,
            "which member of the tab column the focus is on must not change the edit"
        );
    }
}
