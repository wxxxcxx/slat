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
use crate::column_tabs::ColumnMode;
use crate::config::Config;
use crate::ecs::DockPosition;
use crate::ecs::column_tabs_presentation::{
    TabsSelectionState, initialize_selection_from_confirmed_focus,
};
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::{ConfirmedFocus, LayoutPlacement};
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
#[allow(
    clippy::too_many_arguments,
    reason = "column-mode joins focus admission, layout intent, selection initialization, and reprojection in one atomic command"
)]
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
    confirmed_focus: ConfirmedFocus,
    focus: Res<FocusCoordinator>,
    config: Res<Config>,
    mut selection: ResMut<TabsSelectionState>,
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
    let Some((strip_entity, mut strip, parent, visible)) = strips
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
    let next = match command {
        ColumnModeCommand::Stack => Some(ColumnMode::Stack),
        ColumnModeCommand::Tabs => Some(ColumnMode::Tabs),
        ColumnModeCommand::Clear => None,
        ColumnModeCommand::Cycle => {
            // Cycle pins the opposite of the mode the column presents *now*.
            // That mode has one owner — `LayoutStrip::resolved_mode` — the same
            // answer the column extent and Render read, so cycle can never pin
            // Tabs on a column whose width reserved no bar for Stack, or the
            // other way round.
            let viewport_height = displays
                .get(parent.parent())
                .ok()
                .and_then(|(display, dock)| display.checked_viewport(dock, &config))
                .map(|bounds| bounds.height())
                .ok_or(Rejection::DisplayGeometryStale)?;
            // A column whose stack cannot be projected for this viewport is not
            // one this command may edit. A blocked projection is not "Stack", so
            // it must never be treated as one and flipped to Tabs.
            strip
                .effective_stack_heights_for(index, Some(viewport_height), &|candidate| {
                    placement.height_eligible(candidate)
                })
                .map_err(|_| Rejection::ColumnUnavailable)?;
            Some(strip.resolved_mode(index, Some(viewport_height)).toggled())
        }
    };
    let mode_changed = strip.set_mode_override(column, next)?;
    // A fresh Tabs pin must be state-complete before the next action in this
    // batch runs. Navigation reads `TabsSelectionState` directly; waiting for
    // Update's ownership reconciliation would let a same-batch West choose the
    // first item instead of the confirmed item that was on screen before the
    // pin. The same helper reconciliation uses validates the remembered item
    // against the column's logical items and only commits confirmed focus, so
    // pending focus, an existing valid remembered item, and invalid memory keep
    // their meanings.
    if next == Some(ColumnMode::Tabs)
        && let Some(items) = strip.column_height_items(index)
        && initialize_selection_from_confirmed_focus(
            strip_entity,
            column,
            items,
            confirmed_focus.focused(),
            selection.bypass_change_detection(),
        )
    {
        selection.set_changed();
    }
    if !mode_changed {
        // The requested mode is already in force: only a missing initial
        // selection could have been completed above, so no frame reprojection.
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
