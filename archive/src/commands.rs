use bevy::app::PreUpdate;
use bevy::ecs::entity::{Entity, EntityHashSet};
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageReader;
use bevy::ecs::query::{Has, With};
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::system::{Commands, In, Query, Res, ResMut};
use bevy::math::IRect;
use tracing::{Level, instrument};
use tracing::{debug, error, info};

pub(crate) mod admission;
pub(crate) use admission::{Aftermath, aftermath};
mod column_mode;
mod column_width;
mod display_navigation;
mod layout_edit;
mod query;
mod targeted;
mod transfer;

use display_navigation::{DisplayTarget, display_at, select_display, visible_frame};

use crate::config::Config;
use crate::ecs::column_tabs_presentation::TabsSelectionState;
use crate::ecs::display::FloatingLayer;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::{Column, LayoutStrip, centered_origin_in_viewport};
use crate::ecs::native_space::VisibleNativeSpaceMarker;
use crate::ecs::params::{ActiveDisplay, Windows};
use crate::ecs::window_frame::{checked_frame_size, checked_window_frame};
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, Floating, FocusedMarker, FullWidthMarker,
    NativeFullscreen, ObservedWindowFrame, RaiseWindow, SendMessageTrigger, SpawnCommandsExt,
};
use crate::events::{Event, ReconcileScope};
use crate::manager::{Application, Display, Origin, Size, Window, WindowManager, origin_from};
use crate::platform::WorkspaceId;
use crate::util::round_px;

// The action vocabulary itself lives in `spool-shared-types`, shared with the
// Lua module so every host dispatches the same types.
pub use spool_shared_types::commands::{
    Action, Direction, FocusStep, MouseMove, MoveFocus, Operation, ResizeAxis, ResizeDirection,
};

/// Every strip alongside whether it is focused and visible on its display.
type StripsWithVisibility<'w, 's> = Query<
    'w,
    's,
    (
        &'static ChildOf,
        &'static LayoutStrip,
        Entity,
        Has<ActiveWorkspaceMarker>,
        Has<VisibleNativeSpaceMarker>,
    ),
>;

const MIN_RESIZABLE_WINDOW_SIZE: i32 = 100;

pub fn register_commands(app: &mut bevy::app::App) {
    crate::inspection::register(app);
    app.init_resource::<crate::lifecycle::Lifecycle>();
    query::register_query_commands(app);
    // Empty store so the mock harness and saveless runs still have one to
    // answer from; the real app overwrites it from disk.
    app.init_resource::<crate::ecs::script_state::ScriptStateStore>();
    app.init_resource::<crate::bar::BarRequests>();
    app.add_systems(PreUpdate, crate::ecs::script_state::script_state_handler);
    app.add_systems(
        PreUpdate,
        dispatch_actions.after(crate::ecs::systems::pump_events),
    );
}

/// A single reader owns action order. Cached systems flush their deferred
/// changes and observers before the next action, including nested layout ops.
#[allow(
    clippy::too_many_lines,
    reason = "exhaustive command/source branches share one admission or capture boundary"
)]
pub(crate) fn dispatch_actions(mut messages: MessageReader<Event>, mut commands: Commands) {
    for event in messages.read() {
        if let Event::CheckedActionRequested {
            request,
            respond_to,
        } = event
        {
            let request = request.clone();
            let respond_to = respond_to.clone();
            commands.queue(move |world: &mut bevy::prelude::World| {
                let result = admission::execute(world, request.action);
                let mut receipt = spool_shared_types::wire::AdmissionReceipt::from_result(
                    request.request_id,
                    result
                        .as_ref()
                        .copied()
                        .map_err(|error| error.admission_code().to_owned()),
                );
                if let Err(error) = result {
                    receipt.message = Some(error.to_string());
                }
                _ = respond_to.try_send(spool_shared_types::wire::Response::Admission(receipt));
            });
            continue;
        }
        let Event::ActionRequested { action } = event else {
            if matches!(event, Event::LayoutSpaceRequested { .. }) {
                // A script's plan continuation is not an action, but one gate
                // decides for it too: `admit_deferred` asks the same lifecycle
                // question `insert` asks of the action it continues.
                let event = event.clone();
                commands.queue(move |world: &mut bevy::prelude::World| {
                    if let Err(reason) = admission::admit_deferred(world, event) {
                        debug!(%reason, "deferred native command rejected");
                    }
                });
            }
            continue;
        };
        match action {
            // Lua execution is asynchronous; its returned plan enters this queue later.
            Action::Lua(_) => {}
            action => {
                let action = action.clone();
                commands.queue(move |world: &mut bevy::prelude::World| {
                    if let Err(reason) = admission::admit(world, action) {
                        debug!(%reason, "command rejected");
                    }
                });
            }
        }
    }
}

/// Applies the exact insertion produced by a Bar drag. Both identifiers may
/// name any member of their columns; the complete source column moves.
fn command_reorder_column(
    In(action): In<Action>,
    windows: Windows,
    mut strips: Query<&mut LayoutStrip>,
    mut commands: Commands,
) {
    let Action::ReorderColumn {
        window_id,
        anchor_window_id,
        placement,
    } = action
    else {
        return;
    };
    let Some((_, entity)) = windows.find(window_id) else {
        debug!(window_id, "dragged window is no longer tracked");
        return;
    };
    let Some((_, anchor)) = windows.find(anchor_window_id) else {
        debug!(anchor_window_id, "drop target window is no longer tracked");
        return;
    };
    let Some(mut strip) = strips
        .iter_mut()
        .find(|strip| strip.contains(entity) && strip.contains(anchor))
    else {
        debug!(
            window_id,
            anchor_window_id, "dragged columns share no Space"
        );
        return;
    };
    if !writable_column_range(&windows, &strip, entity, anchor) {
        return;
    }
    if strip.move_column_relative(entity, anchor, placement) {
        commands.reshuffle_around(entity);
        commands.ensure_visible(entity);
    }
}

/// Queues the Bar toggle; the Bar applies it on its next frame.
fn command_toggle_bar_collapse(mut requests: ResMut<crate::bar::BarRequests>) {
    requests.request_toggle_collapse();
}

fn reconcile_windows_handler(mut commands: Commands) {
    commands.trigger(SendMessageTrigger(Event::ReconcileWindows {
        scope: ReconcileScope::All,
    }));
}

fn command_system_overview(
    In(overview): In<crate::platform::mission_control::SystemOverview>,
    manager: Res<WindowManager>,
) {
    if let Err(error) = manager.perform_system_overview(overview) {
        error!(?overview, %error, "unable to request system overview");
    }
}

/// Pending focus owns subsequent commands; an invalid target must not redirect
/// a destructive action back to the previously confirmed window.
fn command_entity(windows: &Windows, focus: &FocusCoordinator) -> Option<Entity> {
    admission::Admission::focused_target_in(windows, focus).ok()
}

fn writable_column_range(windows: &Windows, strip: &LayoutStrip, a: Entity, b: Entity) -> bool {
    let (Ok(a), Ok(b)) = (strip.index_of(a), strip.index_of(b)) else {
        return false;
    };
    strip
        .columns()
        .skip(a.min(b))
        .take(a.abs_diff(b) + 1)
        .flat_map(Column::window_iter)
        .all(|entity| windows.layout_is_writable(entity))
}

/// Retrieves a window `Entity` in a specified direction relative to a `current_window_id` within a `LayoutStrip`.
///
/// # Arguments
///
/// * `direction` - The direction (e.g., `West`, `East`, `First`, `Last`, `North`, `South`).
/// * `current_window_id` - The `Entity` of the current window.
/// * `strip` - A reference to the `LayoutStrip` to search within.
///
/// # Returns
///
/// `Some(Entity)` with the found window's entity, otherwise `None`.
#[instrument(level = Level::DEBUG, ret)]
pub(crate) fn get_window_in_direction(
    direction: &Direction,
    entity: Entity,
    strip: &LayoutStrip,
    focused: Option<Entity>,
) -> Option<Entity> {
    get_window_in_direction_with_tabs_selection(
        direction,
        entity,
        Entity::PLACEHOLDER,
        strip,
        focused,
        None,
    )
}

/// Resolves the window a horizontal or absolute column-direction focus targets.
///
/// A valid remembered Tabs item owns the column's representative. Only when the
/// column has no remembered item (or the remembered identity no longer names one
/// of that column's items) does this fall back to the layout's ordinary
/// representative rule. `fallback_item_index` preserves horizontal navigation's
/// position-biased rule for Stack columns; absolute column targets pass `None`.
fn column_focus_target(
    strip_entity: Entity,
    column_index: usize,
    strip: &LayoutStrip,
    focused: Option<Entity>,
    selection: Option<&TabsSelectionState>,
    fallback_item_index: Option<usize>,
) -> Option<Entity> {
    let column = strip.get(column_index).ok()?;
    let remembered = selection
        .and_then(|selection| selection.get(strip_entity, column.state().id))
        .and_then(|item_id| column.items().iter().find(|item| item.id() == item_id))
        .and_then(|item| item.representative(focused));
    remembered.or_else(|| match fallback_item_index {
        Some(item_index) => column.representative_at_or_last(item_index, focused),
        None => column.representative(focused),
    })
}

/// Directional focus with the active Space's remembered Column Tabs selection.
///
/// `strip_entity` keys that memory. The older no-selection entry point above is
/// kept as a wrapper for pure layout callers and tests that do not own a World.
#[instrument(level = Level::DEBUG, ret)]
pub(crate) fn get_window_in_direction_with_tabs_selection(
    direction: &Direction,
    entity: Entity,
    strip_entity: Entity,
    strip: &LayoutStrip,
    focused: Option<Entity>,
    selection: Option<&TabsSelectionState>,
) -> Option<Entity> {
    let index = strip.index_of(entity).ok()?;

    match direction {
        Direction::West => {
            let target = index.checked_sub(1)?;
            let item_index = strip.get(index).ok()?.position_of(entity)?;
            column_focus_target(
                strip_entity,
                target,
                strip,
                focused,
                selection,
                Some(item_index),
            )
        }
        Direction::East => {
            let target = index.checked_add(1)?;
            let item_index = strip.get(index).ok()?.position_of(entity)?;
            column_focus_target(
                strip_entity,
                target,
                strip,
                focused,
                selection,
                Some(item_index),
            )
        }
        Direction::First => column_focus_target(strip_entity, 0, strip, focused, selection, None),
        Direction::Last => strip.len().checked_sub(1).and_then(|target| {
            column_focus_target(strip_entity, target, strip, focused, selection, None)
        }),
        Direction::Nth(target) => {
            column_focus_target(strip_entity, *target, strip, focused, selection, None)
        }

        // Vertical movement is movement between a column's logical items; a
        // one-item column simply has no neighbour in that direction. Tabs
        // selection is deliberately absent: North/South navigate items.
        Direction::North => {
            let column = strip.get(index).ok()?;
            let position = column.position_of(entity)?;
            position
                .checked_sub(1)
                .and_then(|previous| column.items().get(previous))
                .and_then(|item| item.representative(focused))
        }

        Direction::South => {
            let column = strip.get(index).ok()?;
            let position = column.position_of(entity)?;
            column
                .items()
                .get(position + 1)
                .and_then(|item| item.representative(focused))
        }
    }
}

/// 45° direction cone, closest by squared Euclidean distance.
/// `First` / `Last` are strip-only and return `None`.
pub(crate) fn pick_nearest_in_direction(
    direction: &Direction,
    focused_center: bevy::math::IVec2,
    candidates: impl IntoIterator<Item = (Entity, bevy::math::IVec2)>,
) -> Option<Entity> {
    candidates
        .into_iter()
        .filter_map(|(entity, center)| {
            let dx = center.x - focused_center.x;
            let dy = center.y - focused_center.y;
            let in_direction = match direction {
                Direction::East => dx > 0 && dy.abs() <= dx.abs(),
                Direction::West => dx < 0 && dy.abs() <= dx.abs(),
                Direction::North => dy < 0 && dx.abs() <= dy.abs(),
                Direction::South => dy > 0 && dx.abs() <= dy.abs(),
                Direction::First | Direction::Last | Direction::Nth(_) => return None,
            };
            in_direction.then_some((entity, dx * dx + dy * dy))
        })
        .min_by_key(|(_, dist_sq)| *dist_sq)
        .map(|(entity, _)| entity)
}

fn visible_floating_entities(
    windows: &Windows,
    window_manager: &WindowManager,
    workspace_id: WorkspaceId,
    display_bounds: IRect,
) -> Vec<Entity> {
    let workspace_window_ids: std::collections::HashSet<_> = window_manager
        .windows_in_workspace(workspace_id)
        .ok()
        .map(|ids| ids.into_iter().collect())
        .unwrap_or_default();

    let mut visible = windows
        .iter()
        .filter_map(|(_, entity)| {
            let (window, _, state) = windows.get_tracked(entity)?;
            if !state.is_floating() || !state.is_visible() {
                return None;
            }
            if !workspace_window_ids.contains(&window.id()) {
                return None;
            }
            let frame = windows.observed_frame(entity)?;
            (!display_bounds.intersect(frame).is_empty()).then_some((window.id(), entity))
        })
        .collect::<Vec<_>>();
    visible.sort_unstable_by_key(|(window_id, _)| *window_id);
    visible.into_iter().map(|(_, entity)| entity).collect()
}

fn nearest_float_in_direction(
    direction: &Direction,
    focused_entity: Entity,
    windows: &Windows,
    window_manager: &WindowManager,
    workspace_id: WorkspaceId,
    display_bounds: IRect,
) -> Option<Entity> {
    let focused_center = windows.observed_frame(focused_entity)?.center();

    let candidates =
        visible_floating_entities(windows, window_manager, workspace_id, display_bounds)
            .into_iter()
            .filter(|entity| *entity != focused_entity)
            .filter_map(|entity| {
                windows
                    .observed_frame(entity)
                    .map(|frame| (entity, frame.center()))
            });

    pick_nearest_in_direction(direction, focused_center, candidates)
}

fn floating_focus_target(
    direction: &Direction,
    focused_entity: Entity,
    windows: &Windows,
    window_manager: &WindowManager,
    active_display: &ActiveDisplay,
) -> Option<Entity> {
    let visible = visible_floating_entities(
        windows,
        window_manager,
        active_display.active_strip().id(),
        active_display.screen_area(),
    );
    match direction {
        Direction::First => visible.first().copied(),
        Direction::Last => visible.last().copied(),
        Direction::Nth(_) => None,
        Direction::West | Direction::East | Direction::North | Direction::South => {
            nearest_float_in_direction(
                direction,
                focused_entity,
                windows,
                window_manager,
                active_display.active_strip().id(),
                active_display.screen_area(),
            )
        }
    }
}

fn focus_step_target(step: FocusStep, current: Entity, ordered: &[Entity]) -> Option<Entity> {
    if ordered.len() < 2 {
        return None;
    }

    let index = ordered.iter().position(|candidate| *candidate == current);
    let target = match (step, index) {
        (FocusStep::Next, Some(index)) => (index + 1) % ordered.len(),
        (FocusStep::Previous, Some(0) | None) => ordered.len() - 1,
        (FocusStep::Previous, Some(index)) => index - 1,
        (FocusStep::Next, None) => 0,
    };
    Some(ordered[target])
}

fn focus_by_step(
    step: FocusStep,
    focused_entity: Entity,
    windows: &Windows,
    window_manager: &WindowManager,
    active_display: &ActiveDisplay,
    commands: &mut Commands,
) {
    let active_strip = active_display.active_strip();
    // One cycle over everything focusable in this Space: the tiled strip in
    // strip order, then the visible floating windows in their stable order.
    // Floating windows join the cycle from a tiled focus and the other way
    // round, so `next`/`previous` needs no layer switch first.
    let mut ordered = windows.navigable_strip(active_strip).all_windows();
    ordered.extend(visible_floating_entities(
        windows,
        window_manager,
        active_strip.id(),
        active_display.screen_area(),
    ));

    if let Some(entity) = focus_step_target(step, focused_entity, &ordered) {
        commands.focus_entity(entity, true);
        // Only a strip member has a column to scroll into view. A floating
        // window is in no strip, so its marker would be dropped unread.
        if windows
            .get_tracked(entity)
            .is_some_and(|(_, _, state)| !state.is_floating())
        {
            commands.ensure_visible(entity);
        }
    }
}

/// Directional focus with no origin window: start at the centre of the active
/// display and take the nearest window lying in the pressed direction, using
/// the same 45° cone and squared-distance rule as [`pick_nearest_in_direction`].
///
/// Candidates are everything the user can see and focus on this display: the
/// visible tiled windows of the active strip, plus its visible floating
/// windows. `First`/`Last`/`Nth`, and the step command (no direction), are
/// strip/state-relative and still refuse without a focused window. A compass
/// direction with no window in its cone also refuses — no fallback pick.
fn move_focus_from_screen_centre(
    direction: Option<&Direction>,
    windows: &Windows,
    window_manager: &WindowManager,
    active_display: &ActiveDisplay,
    commands: &mut Commands,
) -> crate::errors::Result<()> {
    let Some(direction) = direction else {
        return Err(crate::errors::Error::rejected("no_focused_window"));
    };
    match direction {
        Direction::West | Direction::East | Direction::North | Direction::South => {}
        Direction::First | Direction::Last | Direction::Nth(_) => {
            return Err(crate::errors::Error::rejected("no_focused_window"));
        }
    }

    let bounds = active_display.screen_area();
    let strip = windows.navigable_strip(active_display.active_strip());
    let mut candidates = strip.all_windows();
    candidates.extend(visible_floating_entities(
        windows,
        window_manager,
        strip.id(),
        bounds,
    ));

    let origin = bounds.center();
    let Some(entity) = pick_nearest_in_direction(
        direction,
        origin,
        candidates.into_iter().filter_map(|entity| {
            windows
                .observed_frame(entity)
                .map(|frame| (entity, frame.center()))
        }),
    ) else {
        return Err(crate::errors::Error::rejected("focus_target_not_found"));
    };

    debug!(target: "spool::navigation", ?origin,
        target_window = ?windows.get(entity).map(|window| window.id()),
        "focus navigation target from screen centre");
    commands.focus_entity(entity, true);
    commands.ensure_visible(entity);
    Ok(())
}

#[cfg(test)]
pub(crate) fn entry_focus_target(
    direction: &Direction,
    strip: &LayoutStrip,
    focused: Option<Entity>,
) -> Option<Entity> {
    entry_focus_target_with_tabs_selection(direction, Entity::PLACEHOLDER, strip, focused, None)
}

pub(crate) fn entry_focus_target_with_tabs_selection(
    direction: &Direction,
    strip_entity: Entity,
    strip: &LayoutStrip,
    focused: Option<Entity>,
    selection: Option<&TabsSelectionState>,
) -> Option<Entity> {
    let target = match direction {
        Direction::East | Direction::First => 0,
        Direction::West | Direction::Last => strip.len().checked_sub(1)?,
        Direction::Nth(index) => *index,
        Direction::North | Direction::South => return None,
    };
    column_focus_target(strip_entity, target, strip, focused, selection, None)
}

fn log_focus_navigation(
    operation: &Operation,
    focus: &FocusCoordinator,
    origin: Entity,
    retained: &LayoutStrip,
    navigable: &LayoutStrip,
    windows: &Windows,
) {
    debug!(target: "spool::navigation", ?operation, space_id = navigable.id(),
        focus = ?focus.snapshot(), ?origin,
        retained = ?retained.all_windows().into_iter().map(|entity| {
            (entity, windows.get_parent_any(entity).map(|(window, _, _)| window.id()))
        }).collect::<Vec<_>>(),
        navigable = ?navigable.all_windows().into_iter().filter_map(|entity| {
            windows.get(entity).map(|window| (entity, window.id()))
        }).collect::<Vec<_>>(),
        "focus navigation projection");
}

/// Handles the "focus" command, moving focus to a window in a specified direction.
///
/// # Arguments
///
/// * `direction` - The `Direction` to move focus (e.g., `Direction::East`).
/// * `current_window` - The `Entity` of the currently focused `Window`.
/// * `strip` - A reference to the active `LayoutStrip`.
/// * `windows` - A query for all `Window` components.
///
/// # Returns
///
/// `Some(Entity)` with the entity of the newly focused window, otherwise `None`.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "focus navigation joins independent ECS inputs and its exhaustive command branches in one admission boundary"
)]
fn command_move_focus(
    In(operation): In<Operation>,
    windows: Windows,
    fullscreen: Query<Entity, With<NativeFullscreen>>,
    active_display: ActiveDisplay,
    window_manager: Res<WindowManager>,
    focus: Res<FocusCoordinator>,
    tabs_selection: Res<TabsSelectionState>,
    mut commands: Commands,
) -> crate::errors::Result<()> {
    let operation = &operation;
    // The one confirmed-focus read for every representative lookup below.
    let focused = windows.focused().map(|(_, entity)| entity);

    let direction = match operation {
        Operation::Focus(direction) => Some(direction),
        Operation::FocusStep(_) => None,
        _ => return Err(crate::errors::Error::rejected("invalid_focus_operation")),
    };

    let navigation_strip = windows.navigable_strip(active_display.active_strip());
    let active_strip = &navigation_strip;
    if let Some(Direction::Nth(index)) = direction {
        let target = column_focus_target(
            active_display.active_strip_entity(),
            *index,
            active_strip,
            focused,
            Some(&tabs_selection),
            None,
        )
        .ok_or_else(|| crate::errors::Error::rejected("column_out_of_range"))?;
        commands.focus_entity(target, true);
        commands.ensure_visible(target);
        return Ok(());
    }

    // Directional focus starts at the window an activation is still in flight
    // for, so a rapid sequence of presses chains from what the last press asked
    // for even before macOS confirms it. Otherwise it starts at the window that
    // is actually focused, and with nothing focused from the centre of the
    // screen instead of refusing: the pressed direction then selects the
    // nearest window lying that way.
    let Some(focused_entity) = focus
        .snapshot()
        .requested_in_space(active_strip.id())
        .or_else(|| windows.focused().map(|(_, entity)| entity))
    else {
        return move_focus_from_screen_centre(
            direction,
            &windows,
            &window_manager,
            &active_display,
            &mut commands,
        );
    };

    log_focus_navigation(
        operation,
        &focus,
        focused_entity,
        active_display.active_strip(),
        active_strip,
        &windows,
    );

    if let Operation::FocusStep(step) = operation {
        focus_by_step(
            *step,
            focused_entity,
            &windows,
            &window_manager,
            &active_display,
            &mut commands,
        );
        return Ok(());
    }

    let Some(direction) = direction else {
        return Ok(());
    };

    if windows
        .get_tracked(focused_entity)
        .is_some_and(|(_, _, state)| state.is_floating() && state.is_visible())
        // Numeric focus is an absolute tiled-column address, even when focus
        // currently sits in the floating layer. This preserves the public
        // 1-based column contract and provides a direct way back into tiling.
        && !matches!(direction, Direction::Nth(_))
    {
        if let Some(entity) = floating_focus_target(
            direction,
            focused_entity,
            &windows,
            &window_manager,
            &active_display,
        ) {
            commands.focus_entity(entity, true);
        }
        return Ok(());
    }

    // If focus is on a window that no longer lives in the active strip
    // (e.g. it just became floating, was minimised on another row, or
    // the OS handed focus to a window we don't track on this strip),
    // `get_window_in_direction` would return None and the user would
    // be unable to leave that window. Enter the active strip from the
    // appropriate side so subsequent presses behave normally.
    let candidate = if active_strip.contains(focused_entity) {
        get_window_in_direction_with_tabs_selection(
            direction,
            focused_entity,
            active_display.active_strip_entity(),
            active_strip,
            focused,
            Some(&tabs_selection),
        )
        .or_else(|| {
            // At the right edge going East, enter the native fullscreen Space.
            (matches!(direction, Direction::East)
                && active_strip
                    .right_neighbour(focused_entity, focused)
                    .is_none())
            .then(|| {
                fullscreen
                    .iter()
                    .find(|entity| !active_strip.contains(*entity))
            })
            .flatten()
        })
    } else {
        entry_focus_target_with_tabs_selection(
            direction,
            active_display.active_strip_entity(),
            active_strip,
            focused,
            Some(&tabs_selection),
        )
    };

    if let Some(entity) = candidate {
        debug!(target: "spool::navigation", ?operation,
            target_window = ?windows.get(entity).map(|window| window.id()),
            "focus navigation target");
        commands.focus_entity(entity, true);
        // Requested focus is already authoritative navigation state. Project
        // its target into the layout immediately so a delayed or dropped AX
        // focus confirmation cannot leave the requested window off-screen.
        // `ensure_visible` is idempotent and only moves the strip by the
        // missing amount; the confirmed-focus path remains responsible for
        // any configured auto-centering.
        commands.ensure_visible(entity);
        return Ok(());
    }

    if let Some(target) = DisplayTarget::from_direction(direction) {
        commands.run_system_cached_with(
            focus_other_display,
            (Some(active_display.display().id()), target),
        );
    }
    Ok(())
}

pub(crate) fn command_focus_floating(
    windows: Windows,
    active_display: ActiveDisplay,
    window_manager: Res<WindowManager>,
    focus: Res<FocusCoordinator>,
    mut commands: Commands,
) {
    let display_bounds = active_display.screen_area();
    let workspace_id = active_display.active_strip().id();
    let visible_floats =
        visible_floating_entities(&windows, &window_manager, workspace_id, display_bounds);
    let is_visible_float = |entity: Entity| -> bool { visible_floats.contains(&entity) };

    let target = focus
        .last_matching(workspace_id, is_visible_float)
        .or_else(|| visible_floats.into_iter().next());

    if let Some(entity) = target {
        commands.focus_entity(entity, true);
    }
}

fn command_focus_tiled(
    active_display: ActiveDisplay,
    windows: Windows,
    focus: Res<FocusCoordinator>,
    mut commands: Commands,
) {
    let active_strip = windows.navigable_strip(active_display.active_strip());
    let workspace_id = active_strip.id();
    let focused = windows.focused().map(|(_, entity)| entity);

    let target = focus
        .last_matching(workspace_id, |entity| active_strip.contains(entity))
        .or_else(|| active_strip.all_columns(focused).into_iter().next());

    if let Some(entity) = target {
        commands.focus_entity(entity, true);
        commands.reshuffle_around(entity);
    }
}

/// Focus-and-raise are deliberately coupled here: macOS AX raise can't lift a
/// window above another app's frontmost window, so the target's app must be
/// made frontmost. Other windows in the new top tier are raised within their
/// own apps' stacks as a best-effort.
fn command_focus_other_layer(
    active_display: ActiveDisplay,
    mut floating_layers: Query<&mut FloatingLayer>,
    focus: Res<FocusCoordinator>,
    window_manager: Res<WindowManager>,
    windows: Windows,
    mut commands: Commands,
) {
    let display_bounds = active_display.screen_area();
    let active_strip = &windows.navigable_strip(active_display.active_strip());
    let workspace_id = active_strip.id();
    let focused = windows.focused().map(|(_, entity)| entity);

    let visible_floats =
        visible_floating_entities(&windows, &window_manager, workspace_id, display_bounds);
    let visible_float = |entity: Entity| -> bool {
        visible_floats.contains(&entity) && !active_strip.contains(entity)
    };

    let focus_floating = !command_entity(&windows, &focus)
        .and_then(|entity| windows.get_tracked(entity))
        .is_some_and(|(_, _, state)| state.is_floating());
    let target = if focus_floating {
        focus
            .last_matching(workspace_id, &visible_float)
            .or_else(|| visible_floats.iter().copied().find(|e| visible_float(*e)))
    } else {
        focus
            .last_matching(workspace_id, |entity| active_strip.contains(entity))
            .or_else(|| active_strip.all_columns(focused).into_iter().next())
    };
    let Some(target) = target else {
        return;
    };

    if let Ok(mut layer) = floating_layers.get_mut(active_display.active_strip_entity()) {
        layer.front = focus_floating;
    } else {
        let layer = FloatingLayer {
            front: focus_floating,
        };
        commands
            .entity(active_display.active_strip_entity())
            .insert(layer);
    }

    if focus_floating {
        windows
            .iter()
            .filter_map(|(_, e)| visible_float(e).then_some(e))
            .for_each(|entity| {
                commands.trigger(RaiseWindow {
                    entity,
                    with_strip: false,
                });
            });
    } else {
        commands.trigger(RaiseWindow {
            entity: target,
            with_strip: true,
        });
        commands.ensure_visible(target);
    }

    commands.focus_entity(target, true);
    debug!("focused other layer: floating={focus_floating}");
}

pub(super) fn resize_step_points(viewport_extent: i32, step: f64) -> Option<i32> {
    if viewport_extent <= 0 || !step.is_finite() || step <= 0.0 {
        return None;
    }
    let points = (step * f64::from(viewport_extent)).round();
    (1.0..=f64::from(i32::MAX))
        .contains(&points)
        .then(|| round_px(points))
}

pub(super) fn floating_resize_frame(
    operation: &Operation,
    frame: IRect,
    viewport: IRect,
    config: &Config,
    limits: Option<(i32, i32, i32, i32)>,
) -> Option<IRect> {
    let step = config.window_resize_step();
    let mut size = frame.size();
    let effective_limits = limits.map(|(min_width, max_width, min_height, max_height)| {
        (min_width.max(1), max_width, min_height.max(1), max_height)
    });
    match operation {
        Operation::Resize { axis, direction } => {
            let (viewport_extent, current, native_min, native_max) = match (axis, effective_limits)
            {
                (ResizeAxis::Width, Some((min, max, _, _))) => (viewport.width(), size.x, min, max),
                (ResizeAxis::Height, Some((_, _, min, max))) => {
                    (viewport.height(), size.y, min, max)
                }
                (ResizeAxis::Width, None) => (
                    viewport.width(),
                    size.x,
                    MIN_RESIZABLE_WINDOW_SIZE,
                    viewport.width(),
                ),
                (ResizeAxis::Height, None) => (
                    viewport.height(),
                    size.y,
                    MIN_RESIZABLE_WINDOW_SIZE,
                    viewport.height(),
                ),
            };
            let floor = MIN_RESIZABLE_WINDOW_SIZE.min(viewport_extent);
            let upper = native_max.min(viewport_extent);
            let lower = native_min.max(floor).min(upper);
            if native_min.max(floor) > upper {
                return None;
            }
            let resized = match *direction {
                ResizeDirection::Grow if current >= upper => return None,
                ResizeDirection::Shrink if current <= lower => return None,
                ResizeDirection::Grow => current
                    .saturating_add(resize_step_points(viewport_extent, step)?)
                    .clamp(lower, upper),
                ResizeDirection::Shrink => current
                    .saturating_sub(resize_step_points(viewport_extent, step)?)
                    .clamp(lower, upper),
            };
            match axis {
                ResizeAxis::Width => size.x = resized,
                ResizeAxis::Height => size.y = resized,
            }
        }
        Operation::SetWidth(ratio) => {
            size.x = checked_ratio_width(*ratio, viewport.width())?;
        }
        Operation::CycleWidth => {
            let current = f64::from(size.x) / f64::from(viewport.width());
            size.x =
                checked_ratio_width(config.next_window_width_preset(current), viewport.width())?;
        }
        _ => return None,
    }
    if let Some((min_width, max_width, min_height, max_height)) = effective_limits {
        let clamp_width = matches!(
            operation,
            Operation::SetWidth(_)
                | Operation::CycleWidth
                | Operation::Resize {
                    axis: ResizeAxis::Width,
                    ..
                }
        );
        let clamp_height = matches!(
            operation,
            Operation::Resize {
                axis: ResizeAxis::Height,
                ..
            }
        );
        if clamp_width {
            let upper = max_width.min(viewport.width());
            if min_width > upper {
                return None;
            }
            size.x = size.x.clamp(min_width, upper);
        }
        if clamp_height {
            let upper = max_height.min(viewport.height());
            if min_height > upper {
                return None;
            }
            size.y = size.y.clamp(min_height, upper);
        }
    }
    checked_window_frame(centered_origin_in_viewport(frame, size, viewport), size)
}

fn checked_ratio_width(ratio: f64, available: i32) -> Option<i32> {
    if available <= 0 || !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    let width = (ratio * f64::from(available)).round();
    (1.0..=f64::from(i32::MAX))
        .contains(&width)
        .then(|| round_px(width))
}

fn apply_column_sizes(sizes: Vec<(Entity, Size)>, commands: &mut Commands) {
    for (entity, size) in sizes {
        if let Ok(mut entry) = commands.get_entity(entity) {
            entry.try_remove::<FullWidthMarker>();
        }
        commands.resize_entity(entity, size);
    }
}

fn tiled_width_ratio(operation: &Operation, current: f64, config: &Config) -> Option<f64> {
    let presets = config.window_width_presets();
    let minimum = presets.first().copied()?;
    let maximum = 1.0_f64;
    if !current.is_finite() || current <= 0.0 {
        return None;
    }
    match operation {
        Operation::SetWidth(ratio) if ratio.is_finite() && *ratio > 0.0 => Some(*ratio),
        Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Grow,
        } if current < maximum => Some((current + config.window_resize_step()).min(maximum)),
        Operation::Resize {
            axis: ResizeAxis::Width,
            direction: ResizeDirection::Shrink,
        } if current > minimum => Some((current - config.window_resize_step()).max(minimum)),
        Operation::Resize {
            axis: ResizeAxis::Width,
            ..
        } => Some(current),
        Operation::CycleWidth => Some(config.next_window_width_preset(current)),
        _ => None,
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct MouseContext<'w, 's> {
    admission: admission::Admission<'w, 's>,
    windows: Windows<'w, 's>,
    window_manager: Res<'w, WindowManager>,
    commands: Commands<'w, 's>,
}

/// The typed legacy adapter uses the same resolved execution path.
fn focus_other_display(input: In<(Option<u32>, DisplayTarget)>, context: MouseContext) {
    if let Err(reason) = checked_focus_other_display(input, context) {
        debug!(%reason,"mouse command rejected");
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "validates source and destination before a single mouse effect"
)]
fn checked_focus_other_display(
    In((source, target)): In<(Option<u32>, DisplayTarget)>,
    context: MouseContext,
) -> crate::errors::Result<()> {
    let MouseContext {
        mut admission,
        windows,
        window_manager,
        mut commands,
    } = context;
    let reject = || crate::errors::Error::rejected("mouse_target_unavailable");
    admission.require_topology().map_err(|_| reject())?;
    if source.is_some_and(|id| admission.active_display() != Some(id)) {
        return Err(reject());
    }
    let Some(source_id) = source.or_else(|| {
        display_at(
            window_manager.cursor_position().map(origin_from)?,
            admission.known_displays().map(|(display, _)| display),
        )
    }) else {
        return Err(reject());
    };
    let Some(target_id) = select_display(
        source_id,
        target,
        admission.known_displays().map(|(display, _)| display),
    ) else {
        return Ok(());
    };
    for id in [source_id, target_id] {
        if admission.display_entity(id).is_err() || admission.visible_space_on_display(id).is_err()
        {
            return Err(reject());
        }
    }
    let (display_entity, viewport) = admission.display_context(target_id).map_err(|_| reject())?;
    let space_id = admission
        .visible_space_on_display(target_id)
        .map_err(|_| reject())?;
    let other_strip = admission
        .owned_strip_including_fullscreen(space_id, display_entity)
        .map_err(|_| reject())?;
    let memberships = admission.memberships().map_err(|_| reject())?;
    let candidate = other_strip
        .all_windows()
        .into_iter()
        .filter_map(|entity| {
            let (window, _, state) = windows.get_tracked(entity)?;
            if !state.is_visible() || memberships.unique_space(window.id()) != Some(space_id) {
                return None;
            }
            Some((
                entity,
                visible_frame(viewport, windows.observed_frame(entity)?)?,
                window.id(),
            ))
        })
        .max_by_key(|(_, frame, id)| (frame.width(), frame.height(), std::cmp::Reverse(*id)));
    let destination = candidate.map_or(viewport, |(_, frame, _)| frame);
    window_manager.warp_mouse(Origin::new(
        destination.min.x.midpoint(destination.max.x),
        destination.min.y.midpoint(destination.max.y),
    ));
    if let Some((entity, _, _)) = candidate {
        commands.focus_entity(entity, true);
    }
    Ok(())
}

type PrintStateWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static Window,
        Entity,
        &'static ChildOf,
        Has<Floating>,
        Option<&'static ObservedWindowFrame>,
    ),
>;

#[instrument(level = Level::DEBUG, skip_all)]
fn print_internal_state_handler(
    focused: Query<(&Window, Entity), With<FocusedMarker>>,
    windows: PrintStateWindows,
    apps: Query<&Application>,
    workspaces: StripsWithVisibility,
    displays: Query<(&Display, Entity, Has<ActiveDisplayMarker>)>,
) {
    let focused = focused.single().ok();
    let print_window = |(window, entity, child, floating, observed): (
        &Window,
        Entity,
        &ChildOf,
        bool,
        Option<&ObservedWindowFrame>,
    )| {
        let bundle_id = apps
            .get(child.parent())
            .ok()
            .and_then(|app| app.bundle_id())
            .unwrap_or_default();
        // The diagnostic reports the physical projection, matching the
        // overlay and inspection readers, not the write-through cache.
        let geometry = observed.map_or_else(
            || "no-frame".to_string(),
            |frame| {
                let frame = frame.0;
                format!(
                    "{}:{}, {}x{}",
                    frame.min.x,
                    frame.min.y,
                    frame.width(),
                    frame.height()
                )
            },
        );
        format!(
            "\tid: {}, {entity}, {geometry}{}{}, bundle: {}, role: {}, subrole: {}, title: '{:.70}'",
            window.id(),
            if focused.is_some_and(|(_, focus)| focus == entity) {
                ", focused"
            } else {
                ""
            },
            if floating { ", Floating" } else { "" },
            bundle_id,
            window.role().unwrap_or_default(),
            window.subrole().unwrap_or_default(),
            window.title().unwrap_or_default()
        )
    };

    let mut seen = EntityHashSet::new();

    for (display, display_entity, active) in displays {
        for (_, strip, strip_entity, active_workspace, visible) in workspaces
            .iter()
            .filter(|child| child.0.parent() == display_entity)
        {
            let windows = strip
                .all_windows()
                .iter()
                .filter_map(|entity| windows.get(*entity).ok())
                .inspect(|(_, entity, ..)| {
                    seen.insert(*entity);
                })
                .map(print_window)
                .collect::<Vec<_>>();

            let display_id = display.id();
            info!(
                "Display {display_id}{}, space id {} ({strip_entity}){}{}: {strip}:\n{}",
                if active { ", active" } else { "" },
                strip.id(),
                if active_workspace { ", active" } else { "" },
                if visible { ", visible" } else { "" },
                windows.join("\n")
            );
        }
    }

    let remaining = windows
        .iter()
        .filter(|entity| !seen.contains(&entity.1))
        .map(print_window)
        .collect::<Vec<_>>();
    info!("Remaining:\n{}", remaining.join("\n"));

    if let Some(pool) = bevy::tasks::ComputeTaskPool::try_get() {
        info!("Running with {} threads", pool.thread_num());
    }
}
