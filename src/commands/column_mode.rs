//! `space layout column-mode`: the one writer of a column's mode override.
//!
//! A mode override is retained layout intent, not a native effect. This module
//! edits the focused column of the active Space and asks Render to reproject the
//! members the mode applies to. It never switches a Space, moves focus, or writes
//! a frame itself.
//!
//! The command has no column argument on purpose: the focused window names the
//! column, so a Stack member, a Tabs member, and a Bar-less single column all
//! resolve through the same membership lookup ([`LayoutStrip::index_of`]).

use bevy::prelude::*;
use tracing::{Level, instrument};

use super::admission::Rejection;
use crate::column_tabs::{ColumnMode, resolve_column_mode};
use crate::config::Config;
use crate::ecs::DockPosition;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::LayoutPlacement;
use crate::ecs::window_frame::WindowFrameReprojectionRequested;
use crate::errors::Result;
use crate::manager::Display;
use spool_shared_types::commands::ColumnModeCommand;

/// Applies one column-mode command to the focused column of the active Space.
///
/// # Errors
///
/// Returns a [`Rejection`] when there is no focused window, when the focus is
/// floating, when the focused window is not a member of the active Space's
/// visible layout, or when the column's height projection cannot answer.
#[instrument(level = Level::DEBUG, skip_all, fields(?command))]
pub(super) fn execute(
    In((space_id, command)): In<(Option<u64>, ColumnModeCommand)>,
    strips: Query<(
        Entity,
        &mut LayoutStrip,
        &ChildOf,
        Has<VisibleNativeSpaceMarker>,
    )>,
    displays: Query<(&Display, Option<&DockPosition>)>,
    placement: LayoutPlacement,
    focus: Res<FocusCoordinator>,
    config: Res<Config>,
    mut commands: Commands,
) -> Result<()> {
    let windows = &placement.windows;
    let entity = super::command_entity(windows, &focus).ok_or(Rejection::NoFocusedWindow)?;
    if windows
        .get_tracked(entity)
        .is_some_and(|(_, _, state)| state.is_floating())
    {
        return Err(Rejection::FloatingFocusHasNoColumn.into());
    }
    let Some((_, mut strip, parent, visible)) = strips
        .into_iter()
        .find(|(_, strip, _, _)| strip.contains(entity))
    else {
        return Err(Rejection::FocusedWindowOutsideSpace.into());
    };
    if !visible || space_id.is_some_and(|id| strip.id() != id) {
        return Err(Rejection::ColumnModeRequiresActiveSpace.into());
    }
    let index = strip
        .index_of(entity)
        .map_err(|_| Rejection::FocusedWindowOutsideSpace)?;
    let column = strip
        .column_state(index)
        .ok_or(Rejection::LayoutNotFound)?
        .id;
    let pinned = strip.mode_override(index);
    let next = match command {
        ColumnModeCommand::Stack => Some(ColumnMode::Stack),
        ColumnModeCommand::Tabs => Some(ColumnMode::Tabs),
        ColumnModeCommand::Clear => None,
        ColumnModeCommand::Cycle => {
            // Cycle pins the opposite of what the column presents *now*, so it
            // asks the same resolver Render asks instead of guessing from the
            // override or from the content alone.
            let viewport_height = displays
                .get(parent.parent())
                .ok()
                .and_then(|(display, dock)| display.checked_viewport(dock, &config))
                .map(|bounds| bounds.height())
                .ok_or(Rejection::DisplayGeometryStale)?;
            let projection = strip
                .effective_stack_heights_for(index, Some(viewport_height), &|candidate| {
                    placement.height_eligible(candidate)
                })
                .map_err(|_| Rejection::ColumnUnavailable)?;
            let effective = resolve_column_mode(
                pinned,
                config.column_default_mode(),
                i64::from(projection.content_height),
                i64::from(viewport_height),
            );
            Some(effective.toggled())
        }
    };
    if !strip.set_mode_override(column, next)? {
        // The requested mode is already in force: nothing to reproject.
        return Ok(());
    }
    let members = strip
        .get(index)
        .map(|column| column.window_iter().collect::<Vec<_>>())
        .unwrap_or_default();
    for member in members {
        commands
            .entity(member)
            .try_insert(WindowFrameReprojectionRequested);
    }
    Ok(())
}
