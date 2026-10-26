#[path = "height_intent.rs"]
mod height;
pub(crate) use height::HeightConstraint;
#[cfg(test)]
pub use height::HeightPolicy;
pub use height::{ColumnHeightProjection, StackItemId, StackItemState};

#[path = "layout_intent.rs"]
mod intent;
use height::native_height_constraint;
pub use intent::{
    ColumnId, ColumnState, EffectiveColumnWidth, WidthConstraint, WidthIntent,
    WidthProjectionBlocked, native_width_constraint, project_column_width,
};

use bevy::app::{App, Plugin, Update};
use bevy::ecs::change_detection::{DetectChanges, DetectChangesMut, Ref};
use bevy::ecs::component::Component;
use bevy::ecs::entity::{Entity, EntityHashMap, EntityHashSet};
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::lifecycle::RemovedComponents;
use bevy::ecs::query::{Added, Changed, Has, Or, With, Without};
use bevy::ecs::schedule::IntoScheduleConfigs as _;
use bevy::ecs::schedule::common_conditions::{not, resource_exists};
use bevy::ecs::system::{Commands, Local, ParamSet, Populated, Query, Res, Single};
use bevy::math::IRect;
use bevy::time::{Time, Timer, TimerMode};
use spool_shared_types::commands::Placement;
use std::collections::VecDeque;
use stdext::function_name;
use tracing::{Level, debug, instrument, trace, warn};

use crate::config::Config;
use crate::ecs::params::Windows;
use crate::ecs::window_frame::{
    WindowFrameProjectionHold, WindowFrameProjectionRevision, WindowFrameReprojectionRequested,
    checked_frame_size, checked_window_frame,
};
use crate::ecs::workspace::{PendingSpaceDestruction, WindowSpaceReassignmentPending};
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, Bounds, ColumnScrolling, DesiredWindowFrame,
    DockPosition, EnsureVisibleMarker, Floating, Initializing, LayoutPosition,
    NativeWindowSizeRange, ObservedWindowFrame, Position, PresentedWindowFrame,
    ReshuffleAroundMarker, Scrolling, SpawnCommandsExt, StripOffset, TilingIneligibleFloat,
    WindowFrameMotion,
};
use crate::errors::{Error, Result};
use crate::manager::{Display, Origin, Size, Window, WindowManager, WindowSizeRangeObservation};
use crate::platform::WorkspaceId;
use crate::util::round_px;

use super::native_space::VisibleNativeSpaceMarker;
use super::reconcile::WindowUnavailable;
use super::tabs_runtime::{TabsRuntimeMode, TabsSelectionState};
use super::{diff, render};

pub struct LayoutEventsPlugin;

/// A strip, its entity, origin, display, and whether it's the active one.
/// Shared by [`reshuffle_layout_strip`] and [`ensure_visible_in_strip`].
type StripPlacements<'w, 's> = Query<
    'w,
    's,
    (
        &'static LayoutStrip,
        Entity,
        &'static StripOffset,
        &'static ChildOf,
        Option<Ref<'static, ActiveWorkspaceMarker>>,
        Option<&'static ColumnScrolling>,
    ),
    Without<PendingSpaceDestruction>,
>;

/// Displays paired with the Dock's current edge, which is what turns a display's
/// raw bounds into the usable viewport.
type DisplayViewports<'w, 's> = Query<'w, 's, (&'static Display, Option<&'static DockPosition>)>;

#[derive(Component)]
pub(crate) struct LayoutViewport(IRect);

impl LayoutViewport {
    pub(crate) fn new(rect: IRect) -> Self {
        Self(rect)
    }
    /// Test-only: production reads the viewport through the strip query.
    #[cfg(test)]
    pub(crate) fn rect(&self) -> IRect {
        self.0
    }
}

type LayoutViewports<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static ChildOf>,
        &'static mut LayoutStrip,
        &'static mut Position,
        &'static mut StripOffset,
        Option<&'static mut LayoutViewport>,
    ),
    Without<PendingSpaceDestruction>,
>;

/// Windows whose logical size changed this tick. Presentation and observed
/// geometry are projections and must never invalidate the layout by themselves.
type ResizedWindows<'w, 's> = Populated<
    'w,
    's,
    Entity,
    (
        (Changed<Bounds>, With<Window>),
        Without<WindowSpaceReassignmentPending>,
    ),
>;

/// Window frames as the layout writes them: the current origin, and the size and
/// slot the layout pass is free to overwrite.
type WindowFrames<'w, 's> = Query<
    'w,
    's,
    (
        &'static Position,
        &'static mut Bounds,
        &'static mut LayoutPosition,
        Option<&'static WindowUnavailable>,
        Option<&'static ObservedWindowFrame>,
    ),
    (
        Without<LayoutStrip>,
        With<Window>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

/// Windows whose strip slot changed this tick. Only Spaces with such a member
/// are re-rendered, so an unchanged Space costs nothing.
type RepositionedWindows<'w, 's> = Query<
    'w,
    's,
    Entity,
    (
        Or<(
            Changed<LayoutPosition>,
            Changed<Bounds>,
            Changed<NativeWindowSizeRange>,
            Added<ObservedWindowFrame>,
            Added<WindowFrameReprojectionRequested>,
        )>,
        With<Window>,
        Without<LayoutStrip>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

/// Every tiled window's live geometry and frame projections, as the render
/// stage reads them and the diff is applied to them.
type ProjectedWindows<'w, 's> = Query<
    'w,
    's,
    (
        &'static Window,
        &'static mut Position,
        &'static Bounds,
        Option<&'static NativeWindowSizeRange>,
        Option<&'static mut DesiredWindowFrame>,
        Option<&'static mut PresentedWindowFrame>,
        Option<&'static ObservedWindowFrame>,
        Option<&'static mut WindowFrameProjectionRevision>,
        Has<TilingIneligibleFloat>,
        Option<&'static super::tiled_visibility::ParkedTile>,
        Option<&'static WindowUnavailable>,
        Has<Floating>,
        Option<&'static WindowFrameProjectionHold>,
    ),
    (
        With<Window>,
        Without<LayoutStrip>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

type ChangedLayoutStrips<'w, 's> = Populated<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        &'static ChildOf,
        &'static StripOffset,
        Option<&'static ColumnScrolling>,
    ),
    (Changed<LayoutStrip>, Without<PendingSpaceDestruction>),
>;

type ReshuffleMarkers<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static LayoutPosition),
    (
        With<ReshuffleAroundMarker>,
        Without<WindowSpaceReassignmentPending>,
        Without<super::tiled_visibility::ParkedTile>,
        Without<super::tiled_visibility::RestoringTile>,
    ),
>;

type EnsureVisibleMarkers<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static LayoutPosition),
    (
        With<EnsureVisibleMarker>,
        Without<WindowSpaceReassignmentPending>,
        Without<super::tiled_visibility::ParkedTile>,
        Without<super::tiled_visibility::RestoringTile>,
    ),
>;

type StableLayoutPositions<'w, 's> = Query<
    'w,
    's,
    &'static mut LayoutPosition,
    (
        With<Window>,
        Without<LayoutStrip>,
        Without<WindowSpaceReassignmentPending>,
    ),
>;

type StableWorkspacePlacements<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LayoutStrip,
        &'static Position,
        Option<&'static Scrolling>,
        &'static ChildOf,
        Has<ActiveWorkspaceMarker>,
        Has<VisibleNativeSpaceMarker>,
    ),
    (With<LayoutStrip>, Without<PendingSpaceDestruction>),
>;

type MutableColumnStrips<'w, 's> = Query<
    'w,
    's,
    (&'static mut LayoutStrip, &'static ChildOf),
    (Without<Window>, Without<PendingSpaceDestruction>),
>;

type RevealColumnStrips<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut LayoutStrip,
        &'static ChildOf,
        Option<&'static ColumnScrolling>,
    ),
    (Without<Window>, Without<PendingSpaceDestruction>),
>;

/// Clamp a window origin to the range where it still touches both viewport
/// edges. For an oversized window this range is reversed: from right-aligned
/// to left-aligned, which lets the strip pan across the hidden content.
pub(crate) fn clamp_origin_to_viewport(origin: Origin, size: Size, viewport: IRect) -> Origin {
    Origin::new(
        clamp_axis_origin(i64::from(origin.x), size.x, viewport.min.x, viewport.max.x),
        clamp_axis_origin(i64::from(origin.y), size.y, viewport.min.y, viewport.max.y),
    )
}

/// Preserves integer center rounding without overflowing the intermediate sum.
pub(crate) fn centered_origin_in_viewport(frame: IRect, size: Size, viewport: IRect) -> Origin {
    let center_x = i64::from(frame.min.x).midpoint(i64::from(frame.max.x));
    let center_y = i64::from(frame.min.y).midpoint(i64::from(frame.max.y));
    Origin::new(
        clamp_axis_origin(
            center_x - i64::from(size.x / 2),
            size.x,
            viewport.min.x,
            viewport.max.x,
        ),
        clamp_axis_origin(
            center_y - i64::from(size.y / 2),
            size.y,
            viewport.min.y,
            viewport.max.y,
        ),
    )
}

fn clamp_axis_origin(origin: i64, size: i32, near: i32, far: i32) -> i32 {
    let near = i64::from(near);
    let far = i64::from(far) - i64::from(size);
    let minimum = near.min(far).max(i64::from(i32::MIN));
    let maximum = near
        .max(far)
        .min(i64::from(i32::MAX) - i64::from(size).max(0));
    // Both the origin and its positive-size endpoint remain representable.
    #[allow(clippy::cast_possible_truncation)]
    {
        origin.clamp(minimum, maximum) as i32
    }
}

impl Plugin for LayoutEventsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // Wait for finish_setup before tiling: until then every window
                // sits in the active strip regardless of its real display.
                (
                    super::window_frame::apply_window_frame_requests,
                    super::tiled_visibility::release_detached,
                    refresh_native_window_size_ranges,
                    sync_window_width_constraints,
                    sync_stack_height_constraints,
                    initialize_stack_height_policies,
                    clamp_column_scroll_offsets,
                    ensure_focused_column_visible,
                    display_viewport_changed,
                    super::triggers::refresh_column_width_defaults,
                    layout_sizes_changed,
                    scroll_strip_after_layout_change,
                    layout_strip_changed,
                    reshuffle_layout_strip,
                    ensure_visible_in_strip,
                    position_layout_strips,
                    position_layout_windows,
                    super::tiled_visibility::finish_restore,
                )
                    .chain()
                    .after(super::tabs_runtime::sync_tabs_runtime_mode)
                    .after(super::systems::finish_setup)
                    .after(super::display::reconcile_displays)
                    .after(super::native_space::reconcile_native_spaces)
                    .after(super::workspace::reconcile_native_fullscreen)
                    .run_if(not(resource_exists::<Initializing>)),
            ),
        );
    }
}

const NATIVE_SIZE_REFRESH_INTERVAL: f32 = 2.0;

/// Refreshes `WindowServer`'s declared outer-frame limits without making a native
/// read on every layout tick. A failed read keeps the previous observation.
fn refresh_native_window_size_ranges(
    time: Res<Time>,
    manager: Res<WindowManager>,
    mut windows: Query<(Entity, &Window, &mut NativeWindowSizeRange)>,
    mut timer: Local<Option<Timer>>,
) {
    let timer = timer.get_or_insert_with(|| {
        Timer::from_seconds(NATIVE_SIZE_REFRESH_INTERVAL, TimerMode::Repeating)
    });
    timer.tick(time.delta());
    if !timer.just_finished() {
        return;
    }

    let window_ids = windows
        .iter()
        .map(|(_, window, _)| window.id())
        .collect::<Vec<_>>();
    let ranges = match manager.window_size_ranges(&window_ids) {
        Ok(ranges) => ranges,
        Err(error) => {
            debug!(%error, "unable to refresh native size constraints");
            return;
        }
    };
    for (_, window, mut previous) in &mut windows {
        let window_id = window.id();
        let Some(observation) = ranges.get(&window_id) else {
            // A missing native record is not an answer. Keep a prior known
            // state; an initial miss remains Unknown and is retried by the timer.
            continue;
        };
        let next = match observation {
            WindowSizeRangeObservation::Bounded(range) => NativeWindowSizeRange::Known(*range),
            WindowSizeRangeObservation::Unbounded => NativeWindowSizeRange::KnownUnbounded,
            WindowSizeRangeObservation::Unusable => {
                // A malformed record cannot revoke a previously accepted native
                // declaration. Keep it and retry on the next refresh.
                continue;
            }
        };
        if previous.set_if_neq(next) {
            debug!(window_id, ?next, "updated native window size range");
        }
    }
}

/// Projects each column's native outer-frame limits into the strip's slot
/// coordinates. The original width intent is never edited; only the effective
/// width is constrained.
fn sync_window_width_constraints(
    windows: Query<(&Window, Option<&NativeWindowSizeRange>)>,
    mut strips: Query<&mut LayoutStrip, Without<Window>>,
) {
    for mut strip in &mut strips {
        let columns = strip
            .columns()
            .enumerate()
            .filter_map(|(index, column)| {
                Some((
                    strip.column_state(index)?.id,
                    column.window_iter().collect::<Vec<_>>(),
                ))
            })
            .collect::<Vec<_>>();
        let mut changed = false;
        for (column_id, members) in columns {
            let constraints = members
                .into_iter()
                .filter_map(|entity| {
                    let Ok((window, range)) = windows.get(entity) else {
                        return Some(WidthConstraint::Unsupported);
                    };
                    match range {
                        Some(NativeWindowSizeRange::Known(range)) => Some(native_width_constraint(
                            f64::from(range.min.x),
                            f64::from(range.max.x),
                            f64::from(window.padding().horizontal),
                        )),
                        Some(NativeWindowSizeRange::KnownUnbounded) => None,
                        Some(NativeWindowSizeRange::Unknown) | None => {
                            Some(WidthConstraint::Unsupported)
                        }
                    }
                })
                .collect::<Vec<_>>();
            match strip
                .bypass_change_detection()
                .set_native_column_constraints(column_id, constraints)
            {
                Ok(true) => changed = true,
                Ok(false) => {}
                Err(error) => {
                    warn!(?error, "unable to update native width constraints");
                }
            }
        }
        if changed {
            strip.set_changed();
        }
    }
}

/// Combines each stack item's member constraints into one padded height interval.
/// A group must satisfy every member, so floors take the maximum and ceilings the
/// minimum. An impossible combination is retained for the projector to report.
fn sync_stack_height_constraints(
    windows: Query<(&Window, Option<&NativeWindowSizeRange>)>,
    mut strips: Query<&mut LayoutStrip, Without<Window>>,
) {
    for mut strip in &mut strips {
        let items = strip
            .columns()
            .enumerate()
            .flat_map(|(index, _)| {
                strip
                    .column_height_items(index)
                    .into_iter()
                    .flatten()
                    .map(|item| (item.id, item.members.clone()))
            })
            .collect::<Vec<_>>();
        let mut changed = false;
        for (item_id, members) in items {
            let mut combined: Option<HeightConstraint> = None;
            for entity in members {
                let Ok((window, range)) = windows.get(entity) else {
                    continue;
                };
                let Some(NativeWindowSizeRange::Known(range)) = range else {
                    // Unknown evidence contributes no trusted height interval.
                    // Any real projection error remains scoped to this column at
                    // the render and commit gates.
                    continue;
                };
                let Some(constraint) =
                    native_height_constraint(range.min.y, range.max.y, window.padding().vertical)
                else {
                    continue;
                };
                combined = Some(match combined {
                    Some(current) => HeightConstraint {
                        min: current.min.max(constraint.min),
                        max: current.max.min(constraint.max),
                    },
                    None => constraint,
                });
            }
            match strip
                .bypass_change_detection()
                .set_native_height_constraint(item_id, combined)
            {
                Ok(true) => changed = true,
                Ok(false) => {}
                Err(error) => warn!(?error, "unable to update native height constraints"),
            }
        }
        if changed {
            strip.set_changed();
        }
    }
}

fn initialize_stack_height_policies(
    config: Res<Config>,
    mut strips: Query<&mut LayoutStrip, (Without<Window>, Without<PendingSpaceDestruction>)>,
) {
    let balanced = config.stack_balance_on_enter();
    for mut strip in &mut strips {
        let mut changed = false;
        for index in 0..strip.len() {
            match strip
                .bypass_change_detection()
                .initialize_height_policy(index, balanced)
            {
                Ok(value) => changed |= value,
                Err(error) => warn!(?error, "unable to initialize stack height policy"),
            }
        }
        if changed {
            strip.set_changed();
        }
    }
}

fn ensure_focused_column_visible(
    focused: Single<Entity, Added<crate::ecs::FocusedMarker>>,
    mut strips: RevealColumnStrips,
    displays: Query<(&Display, Option<&DockPosition>)>,
    windows: Windows,
    config: Res<Config>,
) {
    let entity = *focused;
    if windows.get(entity).is_none() {
        return;
    }
    let Some((mut strip, parent, column_scrolling)) = strips
        .iter_mut()
        .find(|(strip, _, _)| strip.contains(entity))
    else {
        return;
    };
    if column_scrolling.is_some() {
        return;
    }
    let Ok((display, dock)) = displays.get(parent.parent()) else {
        return;
    };
    let viewport_height = display.viewport(dock, &config).height();
    let center = config.position_mode() == crate::position::PositionMode::Center;
    let target = strip.column_scroll_target(
        entity,
        Some(viewport_height),
        &|candidate| windows.get(candidate).is_some(),
        center,
    );
    let offset = match target {
        Ok(Some(offset)) => offset,
        Ok(None) => return,
        Err(error) => {
            debug!(%error, "unable to derive focused column scroll offset");
            return;
        }
    };
    let Ok(index) = strip.index_of(entity) else {
        return;
    };
    match strip
        .bypass_change_detection()
        .set_scroll_offset_y(index, offset)
    {
        Ok(true) => strip.set_changed(),
        Ok(false) => {}
        Err(error) => debug!(%error, "unable to store column scroll offset"),
    }
}

fn clamp_column_scroll_offsets(
    mut strips: MutableColumnStrips,
    displays: Query<(&Display, Option<&DockPosition>)>,
    windows: Windows,
    config: Res<Config>,
) {
    for (mut strip, parent) in &mut strips {
        let Ok((display, dock)) = displays.get(parent.parent()) else {
            continue;
        };
        let viewport = display.viewport(dock, &config).height();
        let mut changed = false;
        for index in 0..strip.len() {
            let target = strip.clamped_scroll_offset(index, Some(viewport), &|candidate| {
                windows.get(candidate).is_some()
            });
            match target {
                Ok(Some(offset)) => match strip
                    .bypass_change_detection()
                    .set_scroll_offset_y(index, offset)
                {
                    Ok(true) => changed = true,
                    Ok(false) => {}
                    Err(error) => debug!(%error, "unable to clamp column scroll offset"),
                },
                Ok(None) => {}
                Err(error) => debug!(%error, "unable to derive clamped column scroll offset"),
            }
        }
        if changed {
            strip.set_changed();
        }
    }
}

/// Keep the strip's scroll offset local to its display, including while a
/// strip animation is running. Relative window sizes need not change when a
/// monitor moves, so viewport translation must invalidate global positions.
pub(crate) fn display_viewport_changed(
    displays: DisplayViewports,
    mut strips: LayoutViewports,
    config: Res<Config>,
    mut commands: Commands,
) {
    let inherited = WidthIntent::ViewportRatio(
        config
            .preset_column_widths()
            .first()
            .copied()
            .unwrap_or_else(Config::default_column_width),
    );
    for (entity, child, mut strip, mut position, mut strip_offset, previous) in &mut strips {
        let Some((display, dock)) = child.and_then(|child| displays.get(child.parent()).ok())
        else {
            let changed = strip
                .bypass_change_detection()
                .set_width_context(None, inherited);
            let height_changed = strip.bypass_change_detection().set_height_context(None);
            if changed || height_changed {
                strip.set_changed();
            }
            continue;
        };
        let viewport = display.viewport(dock, &config);
        let size = checked_frame_size(viewport);
        let changed = strip
            .bypass_change_detection()
            .set_width_context(size.map(|size| size.x), inherited);
        let height_changed = strip
            .bypass_change_detection()
            .set_height_context(size.map(|size| size.y));
        if changed || height_changed {
            strip.set_changed();
        }
        if checked_frame_size(viewport).is_none() {
            continue;
        }
        if let Some(mut previous) = previous {
            if previous.0 == viewport {
                continue;
            }
            // A viewport change is a structural change. First the present offset
            // is moved into the new coordinate space — an origin move is the
            // same decision in new coordinates, so a display move does not
            // discard the strip's own scroll. The strip is then marked changed
            // so `scroll_strip_after_layout_change` re-derives it: the focused
            // window is brought to place under the mode, and a strip with no
            // focus is clamped against the new size.
            let Some(next_offset) = translate_origin(strip_offset.0, previous.0, viewport) else {
                continue;
            };
            let Some(next_position) = translate_origin(position.0, previous.0, viewport) else {
                continue;
            };
            if strip_offset.0 != next_offset {
                strip_offset.0 = next_offset;
            }
            if position.0 != next_position {
                position.0 = next_position;
            }
            previous.0 = viewport;
        } else {
            // First observation: the strip rests at the display's padded
            // origin. From here it is retained state — the position mode and
            // the range absorb later layout and viewport changes.
            let origin = Origin::new(viewport.min.x, viewport.min.y);
            if strip_offset.0 != origin {
                strip_offset.0 = origin;
            }
            if position.0 != origin {
                position.0 = origin;
            }
            commands
                .entity(entity)
                .insert(LayoutViewport::new(viewport));
        }
        strip.set_changed();
    }
}

/// Move an origin by the shift between two viewports, or `None` when the result
/// does not fit an `i32`.
fn translate_origin(origin: Origin, from: IRect, to: IRect) -> Option<Origin> {
    Some(Origin::new(
        i32::try_from(i64::from(origin.x) + i64::from(to.min.x) - i64::from(from.min.x)).ok()?,
        i32::try_from(i64::from(origin.y) + i64::from(to.min.y) - i64::from(from.min.y)).ok()?,
    ))
}

/// Represents an item within a stack, which can be a single window or one
/// native tab group owned by the App.
#[derive(Clone, Debug, PartialEq)]
pub enum StackItem {
    /// A single window within the stack.
    Single(Entity),
    /// A native tab group inside the stack: one macOS/App tab group, of which
    /// only the selected member is presented.
    NativeTabs(Vec<Entity>),
}

/// The one resolver for "which member of a native tab group represents it".
///
/// The confirmed focus wins when it is one of the group's members; otherwise
/// the remembered selection (`members[0]`) stands. An empty group has no
/// representative. This is the only place a `members.first()` selection read lives.
pub(crate) fn native_tabs_representative(
    tabs: &[Entity],
    focused: Option<Entity>,
) -> Option<Entity> {
    focused
        .filter(|entity| tabs.contains(entity))
        .or_else(|| tabs.first().copied())
}

impl StackItem {
    /// Returns the window that represents this item: the focused member when it
    /// belongs to this item's native tab group, otherwise the remembered first
    /// member.
    pub fn representative(&self, focused: Option<Entity>) -> Option<Entity> {
        match self {
            StackItem::Single(id) => Some(*id),
            StackItem::NativeTabs(tabs) => native_tabs_representative(tabs, focused),
        }
    }

    /// Returns true if the item contains the specified entity.
    pub fn contains(&self, entity: Entity) -> bool {
        match self {
            StackItem::Single(id) => *id == entity,
            StackItem::NativeTabs(tabs) => tabs.contains(&entity),
        }
    }

    /// Returns an iterator over all window entities in this stack item.
    pub fn window_iter(&self) -> StackItemIter<'_> {
        match self {
            StackItem::Single(entity) => StackItemIter::Single(std::iter::once(*entity)),
            StackItem::NativeTabs(tabs) => StackItemIter::NativeTabs(tabs.iter().copied()),
        }
    }
}

pub enum StackItemIter<'a> {
    Single(std::iter::Once<Entity>),
    NativeTabs(std::iter::Copied<std::slice::Iter<'a, Entity>>),
}

impl Iterator for StackItemIter<'_> {
    type Item = Entity;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            StackItemIter::Single(iter) => iter.next(),
            StackItemIter::NativeTabs(iter) => iter.next(),
        }
    }
}

impl DoubleEndedIterator for StackItemIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            StackItemIter::Single(iter) => iter.next_back(),
            StackItemIter::NativeTabs(iter) => iter.next_back(),
        }
    }
}

/// Represents a single panel within a `LayoutStrip`, which can hold a single
/// window, a stack of items, or one native tab group.
#[derive(Clone, Debug, PartialEq)]
pub enum Column {
    /// A panel containing a single window, identified by its `Entity`.
    Single(Entity),
    /// A panel containing a stack of items (windows or native tab groups),
    /// ordered from top to bottom.
    Stack(Vec<StackItem>),
    /// A panel holding one native tab group owned by the App.
    NativeTabs(Vec<Entity>),
}

impl Column {
    #[cfg(feature = "lua")]
    fn item_containing(&self, entity: Entity) -> Option<StackItem> {
        match self {
            Self::Single(id) => (*id == entity).then_some(StackItem::Single(*id)),
            Self::NativeTabs(tabs) => tabs
                .contains(&entity)
                .then(|| StackItem::NativeTabs(tabs.clone())),
            Self::Stack(items) => items.iter().find(|item| item.contains(entity)).cloned(),
        }
    }

    /// Returns the window that represents the panel.
    /// For a `Single` panel, it's the contained window.
    /// For `NativeTabs`, the focused member when it belongs to the group, otherwise
    /// the remembered first member.
    /// For a `Stack`, the first item's representative: a focus inside a later
    /// item does not move the column's identity.
    pub fn representative(&self, focused: Option<Entity>) -> Option<Entity> {
        match self {
            Column::Single(id) => Some(*id),
            Column::Stack(stack) => stack.first().and_then(|item| item.representative(focused)),
            Column::NativeTabs(tabs) => native_tabs_representative(tabs, focused),
        }
    }

    /// Returns an iterator over all window entities in this column
    pub fn window_iter(&self) -> ColumnWindowIter<'_> {
        match self {
            Column::Single(entity) => ColumnWindowIter::Single(std::iter::once(*entity)),
            Column::NativeTabs(tabs) => ColumnWindowIter::NativeTabs(tabs.iter().copied()),
            Column::Stack(items) => {
                ColumnWindowIter::Stack(items.iter().flat_map(StackItem::window_iter))
            }
        }
    }

    /// Returns the entity at the given index, or the last item's representative
    /// if the index exceeds the size. `NativeTabs` keeps its original rule of ignoring
    /// the index and answering the group's representative.
    pub fn representative_at_or_last(
        &self,
        index: usize,
        focused: Option<Entity>,
    ) -> Option<Entity> {
        match self {
            Column::Single(id) => Some(*id),
            Column::Stack(stack) => stack
                .get(index)
                .or_else(|| stack.last())
                .and_then(|item| item.representative(focused)),
            Column::NativeTabs(tabs) => native_tabs_representative(tabs, focused),
        }
    }

    /// Returns the position of an entity within this column (0 for `Single` and
    /// `NativeTabs`, the stack index for `Stack`).
    pub fn position_of(&self, entity: Entity) -> Option<usize> {
        match self {
            Column::Single(id) => (*id == entity).then_some(0),
            Column::Stack(stack) => stack.iter().position(|item| item.contains(entity)),
            Column::NativeTabs(tabs) => tabs.contains(&entity).then_some(0),
        }
    }

    /// Moves the specified entity to the front of its group's selection memory.
    /// For a `Stack`, the item containing the entity swaps it to the front of
    /// that item only; for `NativeTabs`, the column swaps it to the front. Native tab
    /// ordering is stable: the selected tab is tracked by `FocusedMarker`, and
    /// this vector records the remembered selection for when the group holds no
    /// confirmed focus.
    pub(crate) fn move_to_front(&mut self, entity: Entity) {
        match self {
            Column::Single(_) => {}
            Column::Stack(stack) => {
                if let Some(StackItem::NativeTabs(tabs)) =
                    stack.iter_mut().find(|item| item.contains(entity))
                    && let Some(pos) = tabs.iter().position(|&e| e == entity)
                {
                    tabs.swap(0, pos);
                }
            }
            Column::NativeTabs(tabs) => {
                if let Some(pos) = tabs.iter().position(|&e| e == entity) {
                    tabs.swap(0, pos);
                }
            }
        }
    }
}

pub enum ColumnWindowIter<'a> {
    Single(std::iter::Once<Entity>),
    NativeTabs(std::iter::Copied<std::slice::Iter<'a, Entity>>),
    Stack(
        std::iter::FlatMap<
            std::slice::Iter<'a, StackItem>,
            StackItemIter<'a>,
            fn(&'a StackItem) -> StackItemIter<'a>,
        >,
    ),
}

impl Iterator for ColumnWindowIter<'_> {
    type Item = Entity;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Single(iter) => iter.next(),
            Self::NativeTabs(iter) => iter.next(),
            Self::Stack(iter) => iter.next(),
        }
    }
}

/// `LayoutStrip` manages a horizontal strip of `Panel`s, where each panel can contain a single window or a stack of windows.
/// It provides methods for manipulating the arrangement and access to windows within the pane.
#[derive(Clone, Component, Debug, Default)]
pub struct LayoutStrip {
    id: WorkspaceId,
    columns: VecDeque<Column>,
    column_states: VecDeque<ColumnState>,
    structure_revision: u64,
    viewport_width: Option<i32>,
    viewport_height: Option<i32>,
    inherited_width: WidthIntent,
}

struct ColumnLayoutAnchor<'a> {
    index: usize,
    column: &'a Column,
    left: i32,
    width: i32,
    width_ready: bool,
}

impl LayoutStrip {
    pub fn new(id: WorkspaceId) -> Self {
        Self {
            id,
            columns: VecDeque::new(),
            ..Self::default()
        }
    }

    pub fn column_states(&self) -> impl Iterator<Item = &ColumnState> {
        self.column_states.iter()
    }
    pub fn column_state(&self, index: usize) -> Option<&ColumnState> {
        self.column_states.get(index)
    }
    pub fn column_id(&self, entity: Entity) -> Option<ColumnId> {
        self.column_state(self.index_of(entity).ok()?)
            .map(|state| state.id)
    }
    pub fn structure_revision(&self) -> u64 {
        self.structure_revision
    }

    pub fn set_width_intent(&mut self, id: ColumnId, width: WidthIntent) -> Result<bool> {
        width.validate()?;
        let state = self
            .column_states
            .iter_mut()
            .find(|state| state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.width == width {
            // An explicit inherit/reset before first projection is also an
            // initialization choice, even when its value matches the default.
            state.width_initialized = true;
            return Ok(false);
        }
        let revision = state
            .intent_revision
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("column intent revision exhausted".into()))?;
        state.width = width;
        state.width_initialized = true;
        state.restore_width = None;
        state.intent_revision = revision;
        Ok(true)
    }

    pub fn set_column_rule(
        &mut self,
        id: ColumnId,
        source: Entity,
        width: Option<WidthIntent>,
        initial_width: i32,
    ) -> Result<bool> {
        let mut changed = self.set_column_default(id, width)?;
        if let Some(state) = self.column_states.iter_mut().find(|state| state.id == id) {
            if !state.width_initialized {
                if width.is_none()
                    && state.width == WidthIntent::InheritConfig
                    && state.intent_revision == 0
                    && initial_width > 0
                {
                    state.width = WidthIntent::Absolute(f64::from(initial_width));
                    changed = true;
                }
                state.width_initialized = true;
            }
            state.config_source = Some(source);
        }
        Ok(changed)
    }

    pub fn set_column_default(&mut self, id: ColumnId, width: Option<WidthIntent>) -> Result<bool> {
        if let Some(width) = width {
            width.validate()?;
        }
        let state = self
            .column_states
            .iter_mut()
            .find(|state| state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.configured_width == width {
            return Ok(false);
        }
        state.configured_width = width;
        Ok(true)
    }

    /// Replace only trusted current constraints; this never edits intent revision.
    #[cfg(test)]
    pub fn set_column_constraints(
        &mut self,
        id: ColumnId,
        constraints: Vec<WidthConstraint>,
    ) -> Result<bool> {
        let state = self
            .column_states
            .iter_mut()
            .find(|state| state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.constraints == constraints {
            return Ok(false);
        }
        state.constraints = constraints;
        Ok(true)
    }

    /// Replaces the native capability constraints for one column. This is
    /// deliberately separate from [`Self::set_column_constraints`]: a failed or
    /// withdrawn native observation clears only what the native path supplied.
    pub(crate) fn set_native_column_constraints(
        &mut self,
        id: ColumnId,
        constraints: Vec<WidthConstraint>,
    ) -> Result<bool> {
        let state = self
            .column_states
            .iter_mut()
            .find(|state| state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        if state.native_constraints == constraints {
            return Ok(false);
        }
        state.native_constraints = constraints;
        Ok(true)
    }

    pub fn toggle_full_width(&mut self, id: ColumnId) -> Result<bool> {
        let state = self
            .column_states
            .iter()
            .find(|state| state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let old = state.width;
        let restored = state.restore_width;
        let next = restored.unwrap_or(WidthIntent::ViewportRatio(1.0));
        let changed = self.set_width_intent(id, next)?;
        if let Some(state) = self.column_states.iter_mut().find(|state| state.id == id) {
            state.restore_width = if restored.is_some() { None } else { Some(old) };
        }
        Ok(changed)
    }

    /// Context is derived from this Space's display, never a member's frame.
    pub fn set_width_context(&mut self, viewport: Option<i32>, inherited: WidthIntent) -> bool {
        if self.viewport_width == viewport && self.inherited_width == inherited {
            return false;
        }
        self.viewport_width = viewport;
        self.inherited_width = inherited;
        true
    }

    /// The viewport width this Space's width intents are resolved against, when
    /// the display has been observed. Used to keep a ratio intent a ratio when an
    /// unrealized width aligns to the display.
    pub fn viewport_width(&self) -> Option<i32> {
        self.viewport_width
    }

    /// Read projection of original width. Unknown viewport never invents a ratio.
    pub fn width_ratio(&self, index: usize) -> Option<f64> {
        let state = self.column_state(index)?;
        let intent = match state.width {
            WidthIntent::InheritConfig => state.configured_width.unwrap_or(self.inherited_width),
            explicit => explicit,
        };
        match intent {
            WidthIntent::ViewportRatio(ratio) => Some(ratio),
            WidthIntent::Absolute(points) => {
                Some(points / f64::from(self.viewport_width.filter(|width| *width > 0)?))
            }
            WidthIntent::InheritConfig => None,
        }
    }

    pub fn effective_column_width(
        &self,
        index: usize,
    ) -> std::result::Result<EffectiveColumnWidth, WidthProjectionBlocked> {
        let state = self
            .column_states
            .get(index)
            .ok_or(WidthProjectionBlocked::InvalidIntent)?;
        let width = state.width;
        project_column_width(
            width,
            state.configured_width.unwrap_or(self.inherited_width),
            self.viewport_width,
            state
                .constraints
                .iter()
                .chain(state.native_constraints.iter())
                .copied(),
        )
    }

    pub fn width_budget_is_valid(&self) -> bool {
        let mut total = 0_i32;
        for index in 0..self.len() {
            match self.effective_column_width(index) {
                Ok(width) => {
                    let Some(next) = total.checked_add(width.slot) else {
                        return false;
                    };
                    total = next;
                }
                Err(
                    WidthProjectionBlocked::Unrepresentable | WidthProjectionBlocked::InvalidIntent,
                ) => return false,
                Err(_) => {}
            }
        }
        true
    }

    pub fn width_for_viewport(
        &self,
        index: usize,
        viewport: Option<i32>,
    ) -> std::result::Result<EffectiveColumnWidth, WidthProjectionBlocked> {
        let state = self
            .column_states
            .get(index)
            .ok_or(WidthProjectionBlocked::InvalidIntent)?;
        project_column_width(
            state.width,
            state.configured_width.unwrap_or(self.inherited_width),
            viewport,
            state
                .constraints
                .iter()
                .chain(state.native_constraints.iter())
                .copied(),
        )
    }

    fn structure_changed(&mut self) {
        self.sync_height_items();
        self.structure_revision = self
            .structure_revision
            .checked_add(1)
            .expect("layout structure revision exhausted");
    }

    /// Finds the index of a window within the pane.
    /// If the window is part of a stack, it returns the index of the panel containing the stack.
    ///
    /// # Arguments
    ///
    /// * `entity` - Entity of the window to find.
    ///
    /// # Returns
    ///
    /// `Ok(usize)` with the index if found, otherwise `Err(Error)`.
    pub fn index_of(&self, entity: Entity) -> Result<usize> {
        self.columns
            .iter()
            .position(|column| match column {
                Column::Single(id) => *id == entity,
                Column::Stack(stack) => stack.iter().any(|item| item.contains(entity)),
                Column::NativeTabs(stack) => stack.contains(&entity),
            })
            .ok_or(Error::NotFound(format!(
                "{}: can not find window {entity} in the current pane.",
                function_name!()
            )))
    }

    /// Returns `true` if the strip contains the given entity.
    pub fn contains(&self, entity: Entity) -> bool {
        self.columns.iter().any(|column| match column {
            Column::Single(id) => *id == entity,
            Column::Stack(stack) => stack.iter().any(|item| item.contains(entity)),
            Column::NativeTabs(stack) => stack.contains(&entity),
        })
    }

    /// Inserts a window ID into the pane at a specified position.
    /// The new window will be placed as a `Single` panel.
    ///
    /// # Arguments
    ///
    /// * `after` - The index at which to insert the window. If `after` is greater than or equal to the entity length,
    ///   the window is appended to the end.
    /// * `entity` - Entity of the window to insert.
    pub fn insert_at(&mut self, index: usize, entity: Entity) {
        self.column_states
            .insert(index.min(self.len()), ColumnState::default());
        if index >= self.len() {
            self.columns.push_back(Column::Single(entity));
        } else {
            self.columns.insert(index, Column::Single(entity));
        }
        self.structure_changed();
    }

    /// Appends a window ID as a `Single` panel to the end of the pane.
    ///
    /// # Arguments
    ///
    /// * `entity` - Entity of the window to append.
    pub fn append(&mut self, entity: Entity) {
        if self.contains(entity) {
            return;
        }
        self.columns.push_back(Column::Single(entity));
        self.column_states.push_back(ColumnState::default());
        self.structure_changed();
    }

    /// Moves the complete column containing `entity` to one side of the
    /// complete column containing `anchor`. Returns whether the order changed.
    pub fn move_column_relative(
        &mut self,
        entity: Entity,
        anchor: Entity,
        placement: Placement,
    ) -> bool {
        let (Ok(source), Ok(anchor)) = (self.index_of(entity), self.index_of(anchor)) else {
            return false;
        };
        if source == anchor {
            return false;
        }

        let Some(column) = self.columns.remove(source) else {
            return false;
        };
        let state = self.column_states.remove(source).expect("column metadata");
        let anchor = if source < anchor { anchor - 1 } else { anchor };
        let destination = match placement {
            Placement::Before => anchor,
            Placement::After => anchor + 1,
        };
        self.columns.insert(destination, column);
        self.column_states.insert(destination, state);
        if source != destination {
            self.structure_changed();
        }
        source != destination
    }

    pub(crate) fn column_containing(&self, entity: Entity) -> Option<Column> {
        self.index_of(entity)
            .ok()
            .and_then(|index| self.columns.get(index).cloned())
    }

    /// Appends an already grouped column.
    #[cfg(test)]
    pub(crate) fn append_column(&mut self, column: Column) {
        self.append_column_with_state(column, ColumnState::default());
    }

    pub(crate) fn append_column_with_state(&mut self, column: Column, state: ColumnState) {
        for entity in column.window_iter().collect::<Vec<_>>() {
            self.remove(entity);
        }
        self.columns.push_back(column);
        self.column_states.push_back(state);
        self.structure_changed();
    }

    pub(crate) fn append_strip(&mut self, other: &mut Self) {
        if other.columns.is_empty() {
            return;
        }
        self.columns.append(&mut other.columns);
        self.column_states.append(&mut other.column_states);
        self.structure_changed();
        other.structure_changed();
    }

    /// Removes `selected` windows and returns the same columns with stacks and
    /// tab groups preserved. A fullscreen column becomes a normal single
    /// column when it leaves the native fullscreen Space.
    pub(crate) fn take_windows_preserving_layout(
        &mut self,
        selected: &std::collections::HashSet<Entity>,
    ) -> Self {
        let mut extracted = Self {
            id: self.id,
            columns: self.columns.clone(),
            column_states: self.column_states.clone(),
            ..self.clone()
        };
        let split_item_ids = self
            .column_states
            .iter()
            .flat_map(|state| &state.height_items)
            .filter(|item| {
                item.members.iter().any(|member| selected.contains(member))
                    && item.members.iter().any(|member| !selected.contains(member))
            })
            .map(|item| item.id)
            .collect::<std::collections::HashSet<_>>();
        let split_ids = self
            .columns
            .iter()
            .zip(&self.column_states)
            .filter(|(column, _)| {
                let members = column.window_iter().collect::<Vec<_>>();
                members.iter().any(|e| selected.contains(e))
                    && members.iter().any(|e| !selected.contains(e))
            })
            .map(|(_, state)| state.id)
            .collect::<std::collections::HashSet<_>>();
        for entity in extracted.all_windows() {
            if !selected.contains(&entity) {
                extracted.remove(entity);
            }
        }
        for entity in selected {
            self.remove(*entity);
        }
        for state in self
            .column_states
            .iter_mut()
            .chain(extracted.column_states.iter_mut())
        {
            if split_ids.contains(&state.id) {
                *state = state.split();
            }
            for item in &mut state.height_items {
                if split_item_ids.contains(&item.id) {
                    *item = item.split();
                }
            }
        }
        extracted
    }

    pub fn append_tab_group(&mut self, entities: &[Entity]) {
        let group = dedup_entities(entities);
        if group.is_empty() {
            return;
        }

        // Re-grouping existing members keeps them at their lowest current index;
        // a foreign group lands at the end.
        let index = group
            .iter()
            .filter_map(|entity| self.index_of(*entity).ok())
            .min()
            .unwrap_or(self.len());

        self.insert_tab_group_at(index, &group);
    }

    /// Inserts `entities` as a single column at `index` (clamped to the column
    /// count), after removing any existing occurrences. A one-element group
    /// becomes a `Single` column, more than one a `NativeTabs` column.
    pub fn insert_tab_group_at(&mut self, index: usize, entities: &[Entity]) {
        let group = dedup_entities(entities);
        if group.is_empty() {
            return;
        }

        if self
            .columns
            .get(index)
            .is_some_and(|column| column.window_iter().eq(group.iter().copied()))
        {
            return;
        }
        let preserved = group.iter().find_map(|e| {
            self.index_of(*e)
                .ok()
                .and_then(|i| self.column_states.get(i).cloned())
        });
        for entity in &group {
            self.remove(*entity);
        }
        let preserved = preserved.map(|state| {
            if self
                .column_states
                .iter()
                .any(|existing| existing.id == state.id)
            {
                state.split()
            } else {
                state
            }
        });

        let index = index.min(self.len());
        if group.len() == 1 {
            self.insert_at(index, group[0]);
            if let Some(preserved) = preserved {
                self.column_states[index] = preserved;
            }
        } else if index >= self.len() {
            self.column_states
                .push_back(preserved.clone().unwrap_or_default());
            self.columns.push_back(Column::NativeTabs(group));
        } else {
            self.column_states
                .insert(index, preserved.clone().unwrap_or_default());
            self.columns.insert(index, Column::NativeTabs(group));
        }
        self.structure_changed();
    }

    /// Converts a column containing `leader` to a `NativeTabs` column and adds
    /// `follower`.
    #[cfg(test)]
    pub fn convert_to_native_tabs(&mut self, leader: Entity, follower: Entity) -> Result<()> {
        if self
            .index_of(leader)
            .ok()
            .zip(self.index_of(follower).ok())
            .is_some_and(|(left, right)| left == right)
        {
            return Ok(());
        }
        self.remove(follower);
        let index = self.index_of(leader)?;
        let column = self.columns.remove(index).unwrap();
        match column {
            Column::Single(id) => {
                self.columns
                    .insert(index, Column::NativeTabs(vec![follower, id]));
            }
            Column::Stack(mut items) => {
                if let Some(pos) = items.iter().position(|item| item.contains(leader)) {
                    match &mut items[pos] {
                        StackItem::Single(id) => {
                            let id = *id;
                            items[pos] = StackItem::NativeTabs(vec![follower, id]);
                        }
                        StackItem::NativeTabs(tabs) => {
                            if !tabs.contains(&follower) {
                                tabs.insert(0, follower);
                            }
                        }
                    }
                }
                self.columns.insert(index, Column::Stack(items));
            }
            Column::NativeTabs(mut tabs) => {
                if !tabs.contains(&follower) {
                    tabs.insert(0, follower);
                }
                self.columns.insert(index, Column::NativeTabs(tabs));
            }
        }
        self.structure_changed();
        Ok(())
    }

    /// Removes a window ID from the pane.
    /// If the window is part of a stack or a native tab group, it is removed
    /// from the vector.
    /// If the collection becomes empty or contains only one window, the panel type adjusts accordingly.
    ///
    /// # Arguments
    ///
    /// * `entity` - Entity of the window to remove.
    pub fn remove(&mut self, entity: Entity) {
        let removed = self
            .index_of(entity)
            .ok()
            .and_then(|index| self.columns.remove(index).zip(Some(index)));

        if let Some((column, index)) = removed {
            let count_after_removal = self.columns.len();
            match column {
                Column::Single(_) => {
                    // Already removed from self.columns.
                }
                Column::Stack(mut stack) => {
                    for item in &mut stack {
                        match item {
                            StackItem::Single(_) => {}
                            StackItem::NativeTabs(tabs) => {
                                tabs.retain(|id| *id != entity);
                            }
                        }
                    }
                    stack.retain(|item| match item {
                        StackItem::Single(id) => *id != entity,
                        StackItem::NativeTabs(tabs) => !tabs.is_empty(),
                    });
                    if stack.len() > 1 {
                        self.columns.insert(index, Column::Stack(stack));
                    } else if let Some(remaining_item) = stack.first() {
                        match remaining_item {
                            StackItem::Single(id) => {
                                self.columns.insert(index, Column::Single(*id));
                            }
                            StackItem::NativeTabs(tabs) => {
                                self.columns.insert(index, Column::NativeTabs(tabs.clone()));
                            }
                        }
                    }
                }
                Column::NativeTabs(mut tabs) => {
                    tabs.retain(|id| *id != entity);
                    if tabs.len() > 1 {
                        self.columns.insert(index, Column::NativeTabs(tabs));
                    } else if let Some(remaining_id) = tabs.first() {
                        self.columns.insert(index, Column::Single(*remaining_id));
                    }
                }
            }
            if self.columns.len() == count_after_removal {
                self.column_states.remove(index);
            } else if self.column_states[index].config_source == Some(entity) {
                self.column_states[index].config_source = None;
                self.column_states[index].configured_width = None;
            }
            self.structure_changed();
        }
    }

    /// Retrieves the `Panel` at a specified index in the pane.
    ///
    /// # Arguments
    ///
    /// * `at` - The index from which to retrieve the panel.
    ///
    /// # Returns
    ///
    /// `Ok(Panel)` with the panel if the index is valid, otherwise `Err(Error)`.
    pub fn get(&self, at: usize) -> Result<Column> {
        self.columns
            .get(at)
            .cloned()
            .ok_or(Error::InvalidInput(format!(
                "{}: {at} out of bounds",
                function_name!()
            )))
    }

    /// Swaps the positions of two panels within the pane.
    ///
    /// # Arguments
    ///
    /// * `left` - The index of the first panel.
    /// * `right` - The index of the second panel.
    pub fn swap(&mut self, left: usize, right: usize) {
        if left == right {
            return;
        }
        self.columns.swap(left, right);
        self.column_states.swap(left, right);
        self.structure_changed();
    }

    /// Returns the number of panels in the pane.
    ///
    /// # Returns
    ///
    /// The number of panels as `usize`.
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// Returns the first `Panel` in the pane.
    ///
    /// # Returns
    ///
    /// `Ok(Panel)` with the first panel, otherwise `Err(Error)` if the pane is empty.
    pub fn first(&self) -> Result<Column> {
        self.columns.front().cloned().ok_or(Error::NotFound(format!(
            "{}: can not find first element.",
            function_name!()
        )))
    }

    /// Returns the last `Panel` in the pane.
    ///
    /// # Returns
    ///
    /// `Ok(Panel)` with the last panel, otherwise `Err(Error)` if the pane is empty.
    pub fn last(&self) -> Result<Column> {
        self.columns.back().cloned().ok_or(Error::NotFound(format!(
            "{}: can not find last element.",
            function_name!()
        )))
    }

    pub fn right_neighbour(&self, entity: Entity, focused: Option<Entity>) -> Option<Entity> {
        let index = self.index_of(entity).ok()?;
        let stack_pos = self.columns.get(index)?.position_of(entity)?;
        (index < self.columns.len())
            .then_some(index + 1)
            .and_then(|i| self.columns.get(i))
            .and_then(|col| col.representative_at_or_last(stack_pos, focused))
    }

    pub fn left_neighbour(&self, entity: Entity, focused: Option<Entity>) -> Option<Entity> {
        let index = self.index_of(entity).ok()?;
        let stack_pos = self.columns.get(index)?.position_of(entity)?;
        (index > 0)
            .then(|| index - 1)
            .and_then(|i| self.columns.get(i))
            .and_then(|col| col.representative_at_or_last(stack_pos, focused))
    }

    /// Stacks the containing column onto the column to its left, keeping native
    /// tab entries intact. Leftmost and native fullscreen endpoints are unchanged.
    ///
    /// # Arguments
    ///
    /// * `entity` - Entity of the window to stack.
    ///
    /// # Returns
    ///
    /// `Ok(true)` when changed, `Ok(false)` for an ineligible endpoint, or an
    /// error when the window is not found. Rejected operations preserve the strip.
    pub fn stack(&mut self, entity: Entity) -> Result<bool> {
        let index = self.index_of(entity)?;
        if index == 0 {
            // Can not stack to the left if left most window already.
            return Ok(false);
        }

        let column_to_stack = self.columns.remove(index).unwrap();
        let source_state = self.column_states.remove(index).expect("column metadata");
        self.column_states[index - 1]
            .height_items
            .extend(source_state.height_items);
        let items_to_stack = match column_to_stack {
            Column::Single(id) => vec![StackItem::Single(id)],
            Column::NativeTabs(tabs) => vec![StackItem::NativeTabs(tabs)],
            Column::Stack(items) => items,
        };

        let target_column = self.columns.remove(index - 1).unwrap();
        let new_column = match target_column {
            Column::Single(id) => {
                Column::Stack([vec![StackItem::Single(id)], items_to_stack].concat())
            }
            Column::NativeTabs(tabs) => {
                Column::Stack([vec![StackItem::NativeTabs(tabs)], items_to_stack].concat())
            }
            Column::Stack(items) => Column::Stack([items, items_to_stack].concat()),
        };

        self.columns.insert(index - 1, new_column);
        self.structure_changed();
        Ok(true)
    }

    /// Moves one stack item onto a named column, keeping native tabs together.
    #[cfg(feature = "lua")]
    pub(crate) fn stack_onto(&mut self, entity: Entity, onto: Entity) -> Result<bool> {
        let source = self.index_of(entity)?;
        let target = self.index_of(onto)?;
        if source == target {
            return Ok(false);
        }
        let Some(item) = self.columns[source].item_containing(entity) else {
            return Ok(false);
        };

        let moved_height = self.height_state(entity).cloned();
        for member in item.window_iter() {
            self.remove(member);
        }
        // The target is in another column and cannot have been removed above.
        let target = self.index_of(onto)?;
        if let Some(state) = moved_height {
            self.column_states[target].height_items.push(state);
        }
        match &mut self.columns[target] {
            Column::Single(id) => {
                self.columns[target] = Column::Stack(vec![StackItem::Single(*id), item]);
            }
            Column::NativeTabs(tabs) => {
                let tabs = std::mem::take(tabs);
                self.columns[target] = Column::Stack(vec![StackItem::NativeTabs(tabs), item]);
            }
            Column::Stack(items) => items.push(item),
        }
        self.structure_changed();
        Ok(true)
    }

    /// Exchanges named stack items without splitting native tab groups.
    #[cfg(feature = "lua")]
    pub(crate) fn swap_items(&mut self, first: Entity, second: Entity) -> Result<bool> {
        let left = self.index_of(first)?;
        let right = self.index_of(second)?;
        let (Some(first_item), Some(second_item)) = (
            self.columns[left].item_containing(first),
            self.columns[right].item_containing(second),
        ) else {
            return Ok(false);
        };
        let (Some(first_slot), Some(second_slot)) = (
            self.columns[left].position_of(first),
            self.columns[right].position_of(second),
        ) else {
            return Ok(false);
        };
        if left == right {
            if first_slot == second_slot {
                return Ok(false);
            }
            if let Column::Stack(items) = &mut self.columns[left] {
                items.swap(first_slot, second_slot);
            }
        } else {
            fn replace(column: &mut Column, slot: usize, item: StackItem) {
                if let Column::Stack(items) = column {
                    items[slot] = item;
                } else {
                    *column = match item {
                        StackItem::Single(entity) => Column::Single(entity),
                        StackItem::NativeTabs(tabs) => Column::NativeTabs(tabs),
                    };
                }
            }
            replace(&mut self.columns[left], first_slot, second_item);
            replace(&mut self.columns[right], second_slot, first_item);
        }
        self.structure_changed();
        Ok(true)
    }

    /// Unstacks the window with the given ID from its entity stack.
    /// If the window is in a single panel, no action is taken.
    ///
    /// # Arguments
    ///
    /// * `entity` - Entity of the window to unstack.
    ///
    /// # Returns
    ///
    /// `Ok(true)` when changed, `Ok(false)` when not stacked, or an error when
    /// the window is not found. All eligibility checks precede removal.
    pub fn unstack(&mut self, entity: Entity) -> Result<bool> {
        let index = self.index_of(entity)?;
        let Column::Stack(items) = &self.columns[index] else {
            return Ok(false);
        };
        let item_index = items
            .iter()
            .position(|item| item.contains(entity))
            .ok_or_else(|| Error::NotFound(format!("Entity {entity} not in stack")))?;
        let column = self.columns.remove(index).unwrap();
        let new_state = self.column_states[index].split();
        self.column_states.insert(index + 1, new_state);

        if let Column::Stack(mut items) = column {
            let removed_item = items.remove(item_index);

            // Re-insert the unstacked item as a single/native-tabs panel
            let unstacked_column = match removed_item {
                StackItem::Single(id) => Column::Single(id),
                StackItem::NativeTabs(tabs) => Column::NativeTabs(tabs),
            };
            self.columns.insert(index, unstacked_column);

            // Re-insert the modified stack (if not empty) at the original position
            if !items.is_empty() {
                let new_column = if items.len() == 1 {
                    match items.remove(0) {
                        StackItem::Single(id) => Column::Single(id),
                        StackItem::NativeTabs(tabs) => Column::NativeTabs(tabs),
                    }
                } else {
                    Column::Stack(items)
                };
                self.columns.insert(index, new_column);
            }
            self.structure_changed();
            Ok(true)
        } else {
            unreachable!("validated before removing the source")
        }
    }

    /// Returns a vector of all window IDs present in all panels within the pane, maintaining their order.
    /// For stacked panels, all windows in the stack are included.
    ///
    /// # Returns
    ///
    /// A `Vec<Entity>` containing all window IDs.
    pub fn all_windows(&self) -> Vec<Entity> {
        self.columns
            .iter()
            .flat_map(|column| match column {
                Column::Single(entity) => vec![*entity],
                Column::Stack(items) => items.iter().flat_map(StackItem::window_iter).collect(),
                Column::NativeTabs(ids) => ids.clone(),
            })
            .collect()
    }

    #[cfg(test)]
    pub fn get_column_mut(&mut self, index: usize) -> Option<&mut Column> {
        self.columns.get_mut(index)
    }

    pub fn edit_column(&mut self, index: usize, edit: impl FnOnce(&mut Column)) -> bool {
        let Some(column) = self.columns.get_mut(index) else {
            return false;
        };
        let before = column.clone();
        edit(column);
        if *column == before {
            return false;
        }
        self.structure_changed();
        true
    }

    pub fn all_columns(&self, focused: Option<Entity>) -> Vec<Entity> {
        self.columns
            .iter()
            .filter_map(|column| column.representative(focused))
            .collect()
    }

    /// Writes the selection memory for the group `focused` belongs to: moves the
    /// focused member to the front of its tab group (or stack item). Returns
    /// whether the memory actually moved, so a caller can raise the strip's
    /// change flag only on a real edit. `None` is a no-op with no side effect.
    ///
    /// This is the projection's write primitive. It goes through [`Self::edit_column`]
    /// so a real move keeps the `structure_changed` revision semantics; the
    /// caller wraps it in `bypass_change_detection` and only re-marks the strip
    /// when this returns `true`.
    pub(crate) fn sync_selection_memory(&mut self, focused: Option<Entity>) -> bool {
        let Some(focused) = focused else {
            return false;
        };
        let Ok(index) = self.index_of(focused) else {
            return false;
        };
        self.edit_column(index, |column| column.move_to_front(focused))
    }

    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    pub fn columns(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter()
    }

    #[instrument(level = Level::TRACE, skip_all, fields(layout_strip_height))]
    #[cfg(test)]
    pub fn relative_positions<W>(
        &self,
        layout_strip_height: i32,
        get_window_frame: &W,
    ) -> impl Iterator<Item = (Entity, IRect)>
    where
        W: Fn(Entity) -> Option<IRect>,
    {
        self.relative_positions_with_observed(
            layout_strip_height,
            get_window_frame,
            get_window_frame,
        )
    }

    /// Derives relative frames while reading a blocked column's x anchor from
    /// an actual observation. The authored frame still answers whether a member
    /// participates and supplies its own projected column when width is ready.
    pub fn relative_positions_with_observed<W, O>(
        &self,
        layout_strip_height: i32,
        get_window_frame: &W,
        get_observed_frame: &O,
    ) -> impl Iterator<Item = (Entity, IRect)>
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        let eligible = |entity| {
            get_window_frame(entity)
                .and_then(checked_frame_size)
                .is_some()
        };
        let (anchors, _) = self.column_layout_anchors(get_window_frame, get_observed_frame);
        let mut projected = Vec::new();
        for anchor in anchors {
            // A column with unresolved width publishes no frame of its own. Its
            // stable observed width above only anchors the x coordinate of later
            // independent columns.
            if !anchor.width_ready {
                continue;
            }
            let index = anchor.index;
            let Ok(heights) =
                self.effective_stack_heights_for(index, Some(layout_strip_height), &eligible)
            else {
                // Height projection is column-local. A blocked stack must not
                // withhold independent columns elsewhere in the strip.
                continue;
            };
            let Some(items) = self.column_height_items(index) else {
                continue;
            };
            let max_scroll = heights
                .content_height
                .saturating_sub(layout_strip_height)
                .max(0);
            let scroll = self
                .scroll_offset_y(index)
                .unwrap_or(0)
                .clamp(0, max_scroll);
            let mut next_y = -scroll;
            for &(id, height) in heights.iter() {
                let Some(item) = items.iter().find(|item| item.id == id) else {
                    continue;
                };
                let Some(frame) = checked_window_frame(
                    Origin::new(anchor.left, next_y),
                    Size::new(anchor.width, height.slot),
                ) else {
                    continue;
                };
                next_y = frame.max.y;
                projected.extend(
                    item.members
                        .iter()
                        .copied()
                        .filter(|entity| eligible(*entity))
                        .map(|entity| (entity, frame)),
                );
            }
        }
        projected.into_iter()
    }

    /// Members whose column projection is withheld because an earlier column
    /// has no trusted width anchor.
    ///
    /// This is deliberately narrower than "not in the rendered target": height
    /// failures are column-local, while a missing anchor makes every following
    /// column's x coordinate unknowable. The caller still filters the returned
    /// members for floating/unavailable state before installing a frame hold.
    pub(crate) fn projection_withheld_members<W, O>(
        &self,
        get_window_frame: &W,
        get_observed_frame: &O,
    ) -> EntityHashSet
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        let (_, withheld_from) = self.column_layout_anchors(get_window_frame, get_observed_frame);
        let Some(withheld_from) = withheld_from else {
            return EntityHashSet::default();
        };
        self.columns
            .iter()
            .skip(withheld_from)
            .flat_map(Column::window_iter)
            .filter(|entity| {
                get_window_frame(*entity)
                    .and_then(checked_frame_size)
                    .is_some()
            })
            .collect()
    }

    /// Each laid-out column as its slot origin and slot width, skipping the
    /// columns the projection excludes.
    ///
    /// The width comes from [`Self::effective_column_width`] here — the one
    /// place the layout derivation reads it. A column whose intent cannot be
    /// projected may contribute a stable observed-frame width as an anchor so
    /// later columns keep a real x coordinate. That fallback is presentation-only:
    /// it is never written to intent, and without a trusted observation the
    /// projection stops rather than inventing an edge for dependent columns.
    #[instrument(level = Level::TRACE, skip_all)]
    #[cfg(test)]
    pub fn column_positions<W>(
        &self,
        get_window_frame: &W,
    ) -> impl Iterator<Item = (&Column, i32, i32)>
    where
        W: Fn(Entity) -> Option<IRect>,
    {
        self.column_positions_with_observed(get_window_frame, get_window_frame)
    }

    pub fn column_positions_with_observed<W, O>(
        &self,
        get_window_frame: &W,
        get_observed_frame: &O,
    ) -> impl Iterator<Item = (&Column, i32, i32)>
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        self.column_layout_anchors(get_window_frame, get_observed_frame)
            .0
            .into_iter()
            .map(|anchor| (anchor.column, anchor.left, anchor.width))
    }

    /// One column's placement anchor. `width_ready` distinguishes a projected
    /// slot width from a stable observed-width fallback used only to keep later
    /// columns aligned while this column's intent is unresolved.
    fn column_layout_anchors<'a, W, O>(
        &'a self,
        get_window_frame: &W,
        get_observed_frame: &O,
    ) -> (Vec<ColumnLayoutAnchor<'a>>, Option<usize>)
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        let mut positions = Vec::with_capacity(self.columns.len());
        let mut left = 0_i32;
        let mut withheld_from = None;
        for (index, column) in self.columns.iter().enumerate() {
            let mut stable_width = None;
            let mut participating = false;
            for entity in column.window_iter() {
                let Some(frame) = get_window_frame(entity) else {
                    continue;
                };
                if checked_frame_size(frame).is_none() {
                    continue;
                }
                participating = true;
                if let Some(observed) = get_observed_frame(entity).and_then(checked_frame_size) {
                    stable_width.get_or_insert(observed.x);
                }
            }
            if !participating {
                continue;
            }

            let (width, width_ready) = if let Ok(width) = self.effective_column_width(index) {
                (width.slot, true)
            } else {
                let Some(width) = stable_width else {
                    // An unavailable anchor is unknown. Do not invent one from
                    // authored or presented geometry, and do not slide later
                    // columns back to a made-up edge. Every column after this
                    // one depends on its x extent, so end this projection.
                    withheld_from = Some(index);
                    break;
                };
                (width, false)
            };
            let Some(right) = left.checked_add(width) else {
                return (Vec::new(), Some(0));
            };
            positions.push(ColumnLayoutAnchor {
                index,
                column,
                left,
                width,
                width_ready,
            });
            left = right;
        }
        (positions, withheld_from)
    }

    pub fn tabbed(&self, entity: Entity) -> bool {
        self.index_of(entity)
            .and_then(|idx| self.get(idx))
            .map(|col| match col {
                Column::NativeTabs(tabs) => tabs.contains(&entity),
                Column::Stack(items) => items.iter().any(|item| {
                    if let StackItem::NativeTabs(tabs) = item {
                        tabs.contains(&entity)
                    } else {
                        false
                    }
                }),
                Column::Single(_) => false,
            })
            .is_ok_and(|t| t)
    }

    pub fn tab_group(&self, entity: Entity) -> Option<Vec<Entity>> {
        self.tab_group_members(entity).map(<[Entity]>::to_vec)
    }

    /// Native tabs retain individual identities but only the selected member
    /// represents the physical window for ordinary geometry writes.
    pub(crate) fn is_inactive_tab(&self, entity: Entity, focused: Option<Entity>) -> bool {
        self.tab_group_members(entity)
            .is_some_and(|tabs| native_tabs_representative(tabs, focused) != Some(entity))
    }

    fn tab_group_members(&self, entity: Entity) -> Option<&[Entity]> {
        self.columns.iter().find_map(|column| match column {
            Column::NativeTabs(tabs) if tabs.contains(&entity) && tabs.len() > 1 => {
                Some(tabs.as_slice())
            }
            Column::Stack(items) => items.iter().find_map(|item| match item {
                StackItem::NativeTabs(tabs) if tabs.contains(&entity) && tabs.len() > 1 => {
                    Some(tabs.as_slice())
                }
                StackItem::Single(_) | StackItem::NativeTabs(_) => None,
            }),
            Column::Single(_) | Column::NativeTabs(_) => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{MockWindowApi, WindowPadding, WindowSizeRange};
    #[cfg(feature = "lua")]
    use bevy::ecs::schedule::IntoScheduleConfigs;
    #[cfg(feature = "lua")]
    use bevy::ecs::system::ResMut;
    use bevy::prelude::{App, Entity, World};

    const DISPLAY_WIDTH: i32 = 1200;
    const DISPLAY_HEIGHT: i32 = 800;
    const VIEWPORT_HEIGHT: i32 = 780;
    const COLUMN_WIDTH: i32 = 900;
    const NARROW_WIDTH: i32 = 600;

    #[cfg(feature = "lua")]
    #[derive(Default, bevy::ecs::resource::Resource)]
    struct DesiredFrameWrites(usize);

    #[cfg(feature = "lua")]
    fn count_desired_frame_writes(
        changed: Query<(), Changed<DesiredWindowFrame>>,
        mut writes: ResMut<DesiredFrameWrites>,
    ) {
        writes.0 += changed.iter().count();
    }

    fn spawn_window(world: &mut World, max_width: i32) -> Entity {
        spawn_window_with_height(world, max_width, VIEWPORT_HEIGHT)
    }

    fn spawn_window_with_height(world: &mut World, max_width: i32, max_height: i32) -> Entity {
        let mut mock = MockWindowApi::new();
        mock.expect_padding().return_const(WindowPadding::NONE);
        world
            .spawn((
                Window::new(Box::new(mock)),
                Position(Origin::new(0, 0)),
                Bounds(Size::new(COLUMN_WIDTH, VIEWPORT_HEIGHT)),
                LayoutPosition(Origin::new(0, 0)),
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(100, 100),
                    max: Size::new(max_width, max_height),
                }),
                DesiredWindowFrame(IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)),
                PresentedWindowFrame(IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)),
            ))
            .id()
    }

    fn spawn_display(world: &mut World, active: bool) -> Entity {
        let mut display = world.spawn(Display::new(
            1,
            IRect::new(0, 0, DISPLAY_WIDTH, DISPLAY_HEIGHT),
            20,
        ));
        if active {
            display.insert(ActiveDisplayMarker);
        }
        display.id()
    }

    fn spawn_strip(world: &mut World, display: Entity, window: Entity, active: bool) -> Entity {
        let mut strip = LayoutStrip::new(7);
        strip.append(window);
        strip.set_width_context(Some(COLUMN_WIDTH), WidthIntent::ViewportRatio(0.5));
        let column = strip
            .column_id(window)
            .expect("fixture window must have a column");
        strip
            .set_width_intent(column, WidthIntent::Absolute(f64::from(COLUMN_WIDTH)))
            .expect("fixture width intent must be valid");
        let mut entity = world.spawn((
            strip,
            Position(Origin::new(0, 0)),
            ChildOf(display),
            VisibleNativeSpaceMarker,
        ));
        if active {
            entity.insert(ActiveWorkspaceMarker);
        }
        entity.id()
    }

    fn spawn_stack_strip(
        world: &mut World,
        display: Entity,
        windows: &[Entity],
        active: bool,
    ) -> Entity {
        let mut strip = LayoutStrip::new(7);
        strip.append(windows[0]);
        for window in &windows[1..] {
            strip.append(*window);
            strip.stack(*window).unwrap();
        }
        strip.set_width_context(Some(COLUMN_WIDTH), WidthIntent::ViewportRatio(0.5));
        let column = strip
            .column_id(windows[0])
            .expect("fixture window must have a column");
        strip
            .set_width_intent(column, WidthIntent::Absolute(f64::from(COLUMN_WIDTH)))
            .expect("fixture width intent must be valid");
        let mut entity = world.spawn((
            strip,
            Position(Origin::new(0, 0)),
            ChildOf(display),
            VisibleNativeSpaceMarker,
        ));
        if active {
            entity.insert(ActiveWorkspaceMarker);
        }
        entity.id()
    }

    fn render_app(mode: TabsRuntimeMode) -> App {
        let mut app = App::new();
        app.insert_resource(Config::default());
        app.insert_resource(mode);
        app.init_resource::<TabsSelectionState>();
        app.add_systems(Update, position_layout_windows);
        app
    }

    #[cfg(feature = "lua")]
    fn render_config_app(config: Config) -> App {
        let mut app = App::new();
        app.insert_resource(config);
        app.init_resource::<TabsRuntimeMode>();
        app.init_resource::<TabsSelectionState>();
        app.init_resource::<DesiredFrameWrites>();
        app.add_systems(
            Update,
            (
                crate::ecs::tabs_runtime::sync_tabs_runtime_mode,
                position_layout_windows,
                count_desired_frame_writes,
            )
                .chain(),
        );
        app
    }

    fn desired_frame(world: &mut World, window: Entity) -> IRect {
        world
            .get::<DesiredWindowFrame>(window)
            .expect("rendered window must have a desired frame")
            .0
    }

    fn set_mode(app: &mut App, mode: TabsRuntimeMode) {
        *app.world_mut().resource_mut::<TabsRuntimeMode>() = mode;
    }

    #[test]
    fn tabs_mode_change_alone_relayouts_centering_and_restores_full_width() {
        let mut app = render_app(TabsRuntimeMode::Off);
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let window = spawn_window(world, NARROW_WIDTH);
        let strip = spawn_strip(world, display, window, true);

        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );
        let width_intent = app
            .world()
            .get::<LayoutStrip>(strip)
            .expect("fixture strip")
            .column_state(0)
            .expect("fixture column")
            .width;
        let layout_position = app
            .world()
            .get::<LayoutPosition>(window)
            .expect("fixture layout position")
            .0;

        set_mode(&mut app, TabsRuntimeMode::Enabled);
        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT)
        );
        assert_eq!(
            app.world()
                .get::<LayoutStrip>(strip)
                .expect("fixture strip")
                .column_state(0)
                .expect("fixture column")
                .width,
            width_intent
        );
        assert_eq!(
            app.world()
                .get::<LayoutPosition>(window)
                .expect("fixture layout position")
                .0,
            layout_position
        );

        set_mode(&mut app, TabsRuntimeMode::Off);
        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );

        set_mode(&mut app, TabsRuntimeMode::Enabled);
        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT)
        );

        set_mode(&mut app, TabsRuntimeMode::Diagnostic);
        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );

        set_mode(&mut app, TabsRuntimeMode::Enabled);
        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT)
        );
    }

    #[test]
    #[cfg(feature = "lua")]
    fn config_hot_reload_drives_tabs_mode_relayout_without_same_mode_churn() {
        let mut app = render_config_app(
            Config::try_from(r#"{"options": {"tabs_runtime": "off"}}"#)
                .expect("off config should parse"),
        );
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let window = spawn_window(world, NARROW_WIDTH);
        spawn_strip(world, display, window, true);

        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );

        for (tabs_runtime, expected) in [
            ("enabled", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
            ("off", IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)),
            (
                "diagnostic",
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT),
            ),
            ("enabled", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
        ] {
            let replacement = Config::try_from(
                format!(r#"{{"options": {{"tabs_runtime": "{tabs_runtime}"}}}}"#).as_str(),
            )
            .expect("replacement config should parse");
            let mut config = app.world_mut().resource_mut::<Config>();
            config.replace_inner_from(&replacement);
            config.set_changed();
            app.update();
            assert_eq!(
                desired_frame(app.world_mut(), window),
                expected,
                "config mode {tabs_runtime} should drive the existing relayout path"
            );
        }

        let writes_before_same_mode = app.world().resource::<DesiredFrameWrites>().0;
        let replacement = Config::try_from(r#"{"options": {"tabs_runtime": "enabled"}}"#)
            .expect("same-mode config should parse");
        let mut config = app.world_mut().resource_mut::<Config>();
        config.replace_inner_from(&replacement);
        config.set_changed();
        app.update();
        assert!(
            !app.world().resource_ref::<TabsRuntimeMode>().is_changed(),
            "same-mode config reload must not mark the runtime mode changed"
        );
        assert_eq!(
            app.world().resource::<DesiredFrameWrites>().0,
            writes_before_same_mode,
            "same-mode config reload must not trigger another frame write"
        );
    }

    #[test]
    fn tabs_mode_change_does_not_render_an_inactive_display() {
        let mut app = render_app(TabsRuntimeMode::Off);
        let world = app.world_mut();
        let active_display = spawn_display(world, true);
        let inactive_display = spawn_display(world, false);
        let active_window = spawn_window(world, NARROW_WIDTH);
        let inactive_window = spawn_window(world, NARROW_WIDTH);
        spawn_strip(world, active_display, active_window, true);
        spawn_strip(world, inactive_display, inactive_window, false);

        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), inactive_window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );

        set_mode(&mut app, TabsRuntimeMode::Enabled);
        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), active_window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT)
        );
        assert_eq!(
            desired_frame(app.world_mut(), inactive_window),
            IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
        );
        assert!(
            app.world()
                .get::<WindowFrameMotion>(inactive_window)
                .is_none(),
            "inactive display must not receive a render-driven frame effect"
        );
    }

    #[cfg(feature = "lua")]
    #[test]
    fn a_column_tabs_bar_reload_reprojects_the_window_viewport_in_the_same_frame() {
        // The default table (bottom, 28pt) is the baseline.
        let mut app = render_config_app(Config::try_from("{}").expect("default configuration"));
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let windows = [
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
        ];
        let strip = spawn_stack_strip(world, display, &windows, true);
        {
            let mut strip = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip.initialize_height_policy(0, false).unwrap();
            let ids = strip
                .column_height_items(0)
                .unwrap()
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>();
            for id in ids {
                strip
                    .set_native_height_constraint(
                        id,
                        Some(HeightConstraint {
                            min: 400,
                            max: i32::MAX,
                        }),
                    )
                    .unwrap();
            }
        }

        app.update();
        for window in windows {
            assert_eq!(
                desired_frame(app.world_mut(), window),
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT - 28),
                "the default bottom bar takes 28pt off the window viewport"
            );
        }

        // A hot reload that moves the bar to the top with a new height must land
        // the new viewport in the same frame the new configuration appears in, so
        // no bar can be drawn against frames it does not describe.
        let reloaded = Config::try_from(
            r#"{"column_tabs": {"bar_position": "top", "bar_height": 40, "icon_size": 18}}"#,
        )
        .expect("hot-reload configuration");
        app.world()
            .resource::<Config>()
            .replace_inner_from(&reloaded);
        app.world_mut().resource_mut::<Config>().set_changed();
        app.update();
        for window in windows {
            assert_eq!(
                desired_frame(app.world_mut(), window),
                IRect::new(0, 40, COLUMN_WIDTH, VIEWPORT_HEIGHT),
                "the window viewport starts below a 40pt top bar"
            );
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one end-to-end schedule test proves both transition directions and state retention"
    )]
    fn tabs_and_stack_relayout_on_mode_and_constraint_changes_without_losing_intent() {
        let mut app = render_app(TabsRuntimeMode::Off);
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let windows = [
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
            spawn_window_with_height(world, COLUMN_WIDTH, i32::MAX),
        ];
        let strip = spawn_stack_strip(world, display, &windows, true);
        world
            .entity_mut(windows[1])
            .insert(crate::ecs::FocusedMarker);

        let item_ids = {
            let mut strip = world.get_mut::<LayoutStrip>(strip).unwrap();
            strip.initialize_height_policy(0, false).unwrap();
            let ids = strip
                .column_height_items(0)
                .unwrap()
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>();
            for (id, min) in ids.iter().copied().zip([400, 300, 250]) {
                strip
                    .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                    .unwrap();
            }
            ids
        };
        let authored_state = world
            .get::<LayoutStrip>(strip)
            .unwrap()
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(|item| (item.id, item.weight, item.members.clone()))
            .collect::<Vec<_>>();

        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), windows[0]),
            IRect::new(0, 0, COLUMN_WIDTH, 400)
        );
        assert_eq!(
            desired_frame(app.world_mut(), windows[1]),
            IRect::new(0, 400, COLUMN_WIDTH, 700)
        );
        assert_eq!(
            desired_frame(app.world_mut(), windows[2]),
            IRect::new(0, 700, COLUMN_WIDTH, 950)
        );

        set_mode(&mut app, TabsRuntimeMode::Enabled);
        app.update();

        for window in windows {
            assert_eq!(
                desired_frame(app.world_mut(), window),
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT - 28)
            );
        }

        {
            let mut strip = app.world_mut().get_mut::<LayoutStrip>(strip).unwrap();
            for (id, min) in item_ids.iter().copied().zip([260, 260, 260]) {
                strip
                    .set_native_height_constraint(id, Some(HeightConstraint { min, max: 260 }))
                    .unwrap();
            }
        }
        for window in windows {
            app.world_mut()
                .entity_mut(window)
                .insert(NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(100, 100),
                    max: Size::new(COLUMN_WIDTH, 260),
                }));
        }

        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), windows[0]),
            IRect::new(0, 0, COLUMN_WIDTH, 260)
        );
        assert_eq!(
            desired_frame(app.world_mut(), windows[1]),
            IRect::new(0, 260, COLUMN_WIDTH, 520)
        );
        assert_eq!(
            desired_frame(app.world_mut(), windows[2]),
            IRect::new(0, 520, COLUMN_WIDTH, 780)
        );

        {
            let mut strip = app.world_mut().get_mut::<LayoutStrip>(strip).unwrap();
            for (id, min) in item_ids.iter().copied().zip([400, 300, 250]) {
                strip
                    .set_native_height_constraint(id, Some(HeightConstraint { min, max: i32::MAX }))
                    .unwrap();
            }
        }
        for window in windows {
            app.world_mut()
                .entity_mut(window)
                .insert(NativeWindowSizeRange::KnownUnbounded);
        }

        app.update();

        for window in windows {
            assert_eq!(
                desired_frame(app.world_mut(), window),
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT - 28)
            );
        }
        let current = app.world().get::<LayoutStrip>(strip).unwrap();
        assert_eq!(
            current.column_state(0).unwrap().height_policy,
            crate::ecs::layout::HeightPolicy::Custom
        );
        let current_state = current
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(|item| (item.id, item.weight, item.members.clone()))
            .collect::<Vec<_>>();
        assert_eq!(current_state, authored_state);
    }
}

/// Puts a window into its Space's strip — the one place that decides where a
/// window enters the layout.
///
/// A window arriving for the first time and a window coming back take the same
/// place: the last column. Nothing here reads the configured insert index, the
/// focused column, the slot the window left, or where it currently sits, because
/// all four would have to be remembered or looked up, and none of them is the
/// layout's business. Returns the id of the column it landed in.
pub(crate) fn enter_layout(strip: &mut LayoutStrip, entity: Entity) -> Option<ColumnId> {
    strip.append(entity);
    strip.column_id(entity)
}

impl std::fmt::Display for LayoutStrip {
    /// Formats the `LayoutStrip` for display, showing the arrangement of its panels.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let out = self
            .columns
            .iter()
            .map(|column| format!("{column:?}"))
            .collect::<Vec<_>>();
        write!(f, "[{}]", out.join(", "))
    }
}

/// Deduplicates `entities`, preserving first-seen order.
fn dedup_entities(entities: &[Entity]) -> Vec<Entity> {
    let mut seen = EntityHashSet::default();
    entities
        .iter()
        .copied()
        .filter(|entity| seen.insert(*entity))
        .collect()
}

/// Watches for size changes to windows and if they are changed, signals to the layout strip.
#[instrument(level = Level::DEBUG, skip_all)]
fn layout_sizes_changed(
    changed_sizes: ResizedWindows,
    workspaces: Query<&mut LayoutStrip, Without<PendingSpaceDestruction>>,
) {
    let changed_entities = changed_sizes.iter().collect::<EntityHashSet>();
    workspaces.into_iter().for_each(|mut strip| {
        if strip_has_changed_window(&strip, &changed_entities) {
            strip.set_changed();
        }
    });
}

pub(crate) fn strip_has_changed_window(
    strip: &LayoutStrip,
    changed_entities: &EntityHashSet,
) -> bool {
    strip
        .columns
        .iter()
        .any(|column| column_has_changed_window(column, changed_entities))
}

fn column_has_changed_window(column: &Column, changed_entities: &EntityHashSet) -> bool {
    match column {
        Column::Single(entity) => changed_entities.contains(entity),
        Column::Stack(stack) => stack
            .iter()
            .any(|item| stack_item_has_changed_window(item, changed_entities)),
        Column::NativeTabs(entities) => entities
            .iter()
            .any(|entity| changed_entities.contains(entity)),
    }
}

fn stack_item_has_changed_window(item: &StackItem, changed_entities: &EntityHashSet) -> bool {
    match item {
        StackItem::Single(entity) => changed_entities.contains(entity),
        StackItem::NativeTabs(entities) => entities
            .iter()
            .any(|entity| changed_entities.contains(entity)),
    }
}

/// Watches for changes to `LayoutStrip` (i.e. a window added or window order changed) and
/// re-calculates the logical positions of all the windows in the layout strip.
#[instrument(level = Level::DEBUG, skip_all)]
fn layout_strip_changed(
    changed_strips: ChangedLayoutStrips,
    mut windows: WindowFrames,
    displays: DisplayViewports,
    config: Res<Config>,
) {
    let get_window_frame = |entity| {
        windows
            .get(entity)
            .ok()
            .filter(|(_, _, _, unavailable, _)| {
                unavailable.is_none_or(|state| !state.excludes_from_layout_projection())
            })
            .and_then(|(position, bounds, _, _, _)| checked_window_frame(position.0, bounds.0))
    };
    let get_observed_frame = |entity| {
        windows
            .get(entity)
            .ok()
            .filter(|(_, _, _, unavailable, _)| {
                unavailable.is_none_or(|state| !state.excludes_from_layout_projection())
            })
            .and_then(|(_, _, _, _, observed)| observed.map(|observed| observed.0))
    };

    let changed = changed_strips
        .into_iter()
        .filter_map(|(_, layout_strip, child_of, _, _)| {
            displays
                .get(child_of.parent())
                .map(|(display, dock)| {
                    let height = display.viewport(dock, &config).height();
                    layout_strip.relative_positions_with_observed(
                        height,
                        &get_window_frame,
                        &get_observed_frame,
                    )
                })
                .ok()
        })
        .flatten()
        .collect::<Vec<_>>();

    for (entity, frame) in changed {
        if let Ok((_, mut bounds, mut layout_position, _, _)) = windows.get_mut(entity) {
            if layout_position.0 != frame.min {
                layout_position.0 = frame.min;
            }
            if bounds.0 != frame.size() {
                bounds.0 = frame.size();
            }
        }
    }
}

/// Windows that already owe an exposure pass this frame. A command that moves a
/// window queues one of these markers; that is a user-commanded reorder, so the
/// marker systems own the placement and the structural re-derive stands down.
type WindowPlacementPending<'w, 's> =
    Query<'w, 's, (), Or<(With<EnsureVisibleMarker>, With<ReshuffleAroundMarker>)>>;

/// After a structural change — a column added, removed or resized, or a
/// viewport change — re-derives the offset instead of preserving it.
///
/// The focused window is brought to place under the configured mode; a strip
/// with no focused window only has its offset clamped into the mode's range, so
/// no stale offset can strand it. The old offset is *not* preserved: the mode
/// decides, which is why a column width change moves the screen.
#[instrument(level = Level::DEBUG, skip_all)]
fn scroll_strip_after_layout_change(
    changed_strips: ChangedLayoutStrips,
    displays: DisplayViewports,
    placement: super::params::LayoutPlacement,
    placement_pending: WindowPlacementPending,
    config: Res<Config>,
    mut commands: Commands,
) {
    let focused = placement.windows.focused().map(|(_, entity)| entity);
    let mode = config.position_mode();
    for (strip_entity, strip, child_of, strip_offset, column_scrolling) in changed_strips {
        let Ok((display, dock)) = displays.get(child_of.parent()) else {
            continue;
        };
        let viewport = display.viewport(dock, &config);
        if checked_frame_size(viewport).is_none() {
            continue;
        }
        let Some(entity) = focused.filter(|entity| strip.contains(*entity)) else {
            crate::ecs::scroll::clamp_strip_offset(
                crate::ecs::scroll::ScrollTarget {
                    entity: strip_entity,
                    strip,
                    mode,
                    viewport,
                    current: strip_offset.0,
                },
                &placement.windows,
                &placement.participants,
                &mut commands,
            );
            continue;
        };
        // A command that moves a window (swap, move, stack) queues an exposure
        // marker; that is a user-commanded reorder, and the marker systems own
        // the placement.
        if placement_pending.contains(entity) {
            continue;
        }
        crate::ecs::scroll::scroll_into_view(
            crate::ecs::scroll::ScrollTarget {
                entity: strip_entity,
                strip,
                mode,
                viewport,
                current: strip_offset.0,
            },
            entity,
            strip_offset.0.y,
            &placement.windows,
            &placement.participants,
            &mut commands,
        );
        if column_scrolling.is_none() {
            crate::ecs::scroll::scroll_column_into_view(
                strip_entity,
                strip,
                entity,
                viewport.height(),
                mode,
                &|candidate| {
                    placement.participants.contains(candidate)
                        && placement.windows.target_frame(candidate).is_some()
                },
                &mut commands,
            );
        }
    }
}

pub(crate) fn reshuffle_layout_strip(
    markers: ReshuffleMarkers,
    strips: StripPlacements,
    displays: DisplayViewports,
    placement: super::params::LayoutPlacement,
    config: Res<Config>,
    mut commands: Commands,
) {
    let focused = placement.windows.focused().map(|(_, entity)| entity);
    markers.into_iter().for_each(|(entity, _)| {
        if let Ok(mut cmd) = commands.get_entity(entity) {
            cmd.try_remove::<ReshuffleAroundMarker>();
        }
        let Some((strip, strip_entity, strip_offset, child, active_marker, column_scrolling)) =
            strips.into_iter().find(|strip| strip.0.contains(entity))
        else {
            return;
        };

        if active_marker.is_some_and(|m| m.is_added()) {
            trace!("reshuffle_layout_strip: skipping newly active workspace {strip_entity}");
            return;
        }
        let Ok((active_display, dock)) = displays.get(child.parent()) else {
            return;
        };
        let display_bounds = active_display.viewport(dock, &config);
        if checked_frame_size(display_bounds).is_none() {
            return;
        }
        // A marked window that is not the focused one is being brought back into
        // view — the duplicate focus event macOS sends, a stale frame after a
        // Space transition. It does not move the strip, because there is nothing
        // to expose: a column outside the viewport is drawn as a sliver at the
        // edge, so it is never invisible, and dragging the strip to make it
        // *fully* visible would carry the focused window off the position its
        // mode just chose. Placement belongs to the focused window's mode, and
        // this pass may not overrule it.
        if focused != Some(entity) {
            return;
        }
        // The focused window's placement is the position mode's to decide, and
        // this pass may not overrule it: it runs the same scroll-into-view the
        // focus path uses, so one rule owns the offset.
        crate::ecs::scroll::scroll_into_view(
            crate::ecs::scroll::ScrollTarget {
                entity: strip_entity,
                strip,
                mode: config.position_mode(),
                viewport: display_bounds,
                current: strip_offset.0,
            },
            entity,
            display_bounds.min.y,
            &placement.windows,
            &placement.participants,
            &mut commands,
        );
        if column_scrolling.is_none() {
            crate::ecs::scroll::scroll_column_into_view(
                strip_entity,
                strip,
                entity,
                display_bounds.height(),
                config.position_mode(),
                &|candidate| {
                    placement.participants.contains(candidate)
                        && placement.windows.target_frame(candidate).is_some()
                },
                &mut commands,
            );
        }
    });
}

/// Scrolls the strip the minimum amount needed to keep `EnsureVisibleMarker`
/// entities on-screen at their new layout position. If the entity already fits
/// inside the viewport with the strip where it is, the strip is left alone and
/// the per-window animator slides the entity into its slot. Only when the new
/// slot would fall past an edge does the strip translate, and only by the
/// shortfall — never to anchor the entity to a particular position.
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn ensure_visible_in_strip(
    markers: EnsureVisibleMarkers,
    strips: StripPlacements,
    displays: DisplayViewports,
    windows: Windows,
    config: Res<Config>,
    mut commands: Commands,
) {
    for (entity, layout_position) in markers {
        if let Ok(mut cmd) = commands.get_entity(entity) {
            cmd.try_remove::<EnsureVisibleMarker>();
        }
        let Some((_, strip_entity, strip_position, child, active_marker, _)) =
            strips.into_iter().find(|s| s.0.contains(entity))
        else {
            continue;
        };

        if active_marker.is_some_and(|m| m.is_added()) {
            trace!("ensure_visible_in_strip: skipping newly active workspace {strip_entity}");
            continue;
        }
        let Ok((display, dock)) = displays.get(child.parent()) else {
            continue;
        };
        let Some(size) = windows.size(entity) else {
            continue;
        };
        let viewport = display.viewport(dock, &config);
        if checked_frame_size(viewport).is_none() || size.x <= 0 || size.y <= 0 {
            continue;
        }

        // Where the entity would appear if the strip stays put.
        let candidate_x = i64::from(layout_position.0.x) + i64::from(strip_position.0.x);
        // Clamp into the viewport. If already on-screen, this is a no-op and
        // the strip target equals its current position — no movement.
        let clamped_x = clamp_axis_origin(candidate_x, size.x, viewport.min.x, viewport.max.x);
        let Ok(strip_x) = i32::try_from(i64::from(clamped_x) - i64::from(layout_position.0.x))
        else {
            continue;
        };
        if strip_x == strip_position.0.x {
            continue;
        }
        let strip_target = Origin::new(strip_x, strip_position.0.y);
        trace!("ensure_visible_in_strip: entity {entity}, scroll strip to {strip_target}");
        commands.set_strip_offset(strip_entity, strip_target);
    }
}

/// Strips whose rendered position changed this tick: either their own movement
/// moved them, or a gesture is displacing them.
type MovedStrips<'w, 's> = Populated<
    'w,
    's,
    &'static LayoutStrip,
    (
        Or<(Changed<Position>, Changed<Scrolling>)>,
        Without<PendingSpaceDestruction>,
    ),
>;

/// Marks a strip's members when the strip itself moves, which is what wakes the
/// render for them.
///
/// A strip moves either by its own animation (`Position`) or by a gesture
/// displacing it (`Scrolling`). Both are inputs the render reads, so both must
/// invalidate the members that depend on them.
fn position_layout_strips(moved_strips: MovedStrips, mut windows: StableLayoutPositions) {
    for strip in moved_strips {
        for entity in strip.all_windows() {
            if let Ok(mut position) = windows.get_mut(entity) {
                position.set_changed();
            }
        }
    }
}

/// The projection inputs one strip member needs, by value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StripWindowContext {
    pub(crate) strip_position: Origin,
    pub(crate) swiping: bool,
    pub(crate) stacked: bool,
}

pub(crate) fn projected_window_frame(
    layout_origin: Origin,
    size: Size,
    context: StripWindowContext,
    viewport: IRect,
    horizontal_padding: i32,
    config: &Config,
) -> Option<IRect> {
    let viewport_size = checked_frame_size(viewport)?;
    if size.x <= 0 || size.y <= 0 {
        return None;
    }
    let (_, pad_right, _, pad_left) = config.edge_padding();
    let sliver_width = i64::from(config.sliver_width());
    let sliver_height = sliver_width;
    let h_pad = i64::from(horizontal_padding);
    let width = i64::from(size.x);
    let height = i64::from(size.y);
    let mut x = i64::from(layout_origin.x) + i64::from(context.strip_position.x);
    let mut y = i64::from(layout_origin.y) + i64::from(context.strip_position.y);
    if y < i64::from(i32::MIN)
        || y.checked_add(height)
            .is_none_or(|end| end > i64::from(i32::MAX))
    {
        return None;
    }
    // Off-screen logical offsets can exceed i32 while their visible sliver is
    // representable. Apply the projection before narrowing the coordinates.
    let mut offscreen = false;
    if x + width <= i64::from(viewport.min.x) + h_pad {
        x = i64::from(viewport.min.x) - width + sliver_width - i64::from(pad_left) + h_pad;
        offscreen = true;
    } else if x >= i64::from(viewport.max.x) - h_pad {
        x = i64::from(viewport.max.x) - sliver_width + i64::from(pad_right) - h_pad;
        offscreen = true;
    }
    // Vertical column scrolling uses the same edge-presence rule: an item that
    // is entirely above or below the viewport keeps a small sliver so
    // WindowServer does not relocate a fully off-screen native window.
    if y + height <= i64::from(viewport.min.y) {
        y = i64::from(viewport.min.y) - height + sliver_height;
    } else if y >= i64::from(viewport.max.y) {
        y = i64::from(viewport.max.y) - sliver_height;
    }
    // Keep stacked proportions and full-height swipe behavior unchanged.
    if !context.swiping && offscreen && !context.stacked {
        let inset = round_px(f64::from(viewport_size.y) * (1.0 - config.sliver_height()) / 2.0);
        y += i64::from(inset);
    }
    checked_window_frame(
        Origin::new(i32::try_from(x).ok()?, i32::try_from(y).ok()?),
        size,
    )
}

/// Render's inputs, by value: each member's checked frame, padding, and parking.
/// An unavailable window carries no slot.
fn render_snapshot(
    windows: &mut ProjectedWindows<'_, '_>,
    members: &[Entity],
    center_narrow_items: bool,
) -> EntityHashMap<render::RenderWindow> {
    let mut snapshot = EntityHashMap::default();
    for &entity in members {
        let Ok((
            window,
            position,
            bounds,
            native_range,
            _,
            _,
            observed,
            _,
            tiling_ineligible,
            parked,
            unavailable,
            _,
            _,
        )) = windows.get_mut(entity)
        else {
            continue;
        };
        if unavailable.is_some_and(WindowUnavailable::excludes_from_layout_projection) {
            continue;
        }
        let Some(frame) = checked_window_frame(position.0, bounds.0) else {
            continue;
        };
        let horizontal_padding = window.padding().horizontal;
        let vertical_padding = window.padding().vertical;
        let horizontal_cap = if center_narrow_items {
            native_range.map_or(render::HorizontalCap::Unknown, |range| {
                render::padded_horizontal_cap(*range, horizontal_padding)
            })
        } else {
            render::HorizontalCap::Unknown
        };
        let vertical_cap = if center_narrow_items {
            native_range.map_or(render::VerticalCap::Unknown, |range| {
                render::padded_vertical_cap(*range, vertical_padding)
            })
        } else {
            render::VerticalCap::Unknown
        };
        snapshot.insert(
            entity,
            render::RenderWindow {
                frame,
                observed_frame: observed
                    .map(|observed| observed.0)
                    .filter(|frame| checked_frame_size(*frame).is_some()),
                horizontal_padding,
                horizontal_cap,
                vertical_cap,
                vertical_min: native_range
                    .and_then(|range| render::padded_vertical_min(*range, vertical_padding)),
                tiling_eligible: !tiling_ineligible,
                parking: parked.map(|parked| parked.side),
            },
        );
    }
    snapshot
}

/// The layout the members currently present. This is the feedback edge that
/// makes an interrupted retarget continue from the animated position and speed
/// rather than restarting from a stale target.
fn presented_frames(
    windows: &mut ProjectedWindows<'_, '_>,
    members: &[Entity],
) -> render::DesktopLayout {
    let mut current = render::DesktopLayout::new();
    for &entity in members {
        let Ok((_, position, bounds, _, _, presented, _, _, _, _, unavailable, _, _)) =
            windows.get_mut(entity)
        else {
            continue;
        };
        if unavailable.is_some_and(WindowUnavailable::excludes_from_layout_projection) {
            continue;
        }
        let frame = presented
            .map(|presented| presented.0)
            .or_else(|| checked_window_frame(position.0, bounds.0));
        if let Some(frame) = frame {
            current.insert(entity, frame);
        }
    }
    current
}

/// Applies a rendered target: materializes the derived `DesiredWindowFrame` for
/// every member, and hands each change either a snap or the animation stage.
///
/// `DesiredWindowFrame` is the downstream projection of the target, so it is
/// written for every member — not only for the ones that need to move. A member
/// whose presented frame already equals the target (an external geometry
/// adoption rebased it, say) still takes the derived target as its intent.
fn apply_frame_changes(
    windows: &mut ProjectedWindows<'_, '_>,
    target: &render::DesktopLayout,
    changes: &[diff::FrameChange],
    commands: &mut Commands,
    projection_revision: u64,
) {
    let moving = changes
        .iter()
        .map(|change| (change.entity, change))
        .collect::<EntityHashMap<&diff::FrameChange>>();
    for (entity, to) in target.entries() {
        let Ok((_, mut position, _, _, desired, presented, _, revision, _, _, _, _, _)) =
            windows.get_mut(entity)
        else {
            continue;
        };
        // `Position` stays a compatibility projection of the final target, never
        // the animated origin.
        if position.0 != to.min {
            position.0 = to.min;
        }
        if let Some(mut revision) = revision {
            let next = WindowFrameProjectionRevision(projection_revision);
            revision.set_if_neq(next);
        } else if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_insert(WindowFrameProjectionRevision(projection_revision));
        }
        if let Ok(mut entity_commands) = commands.get_entity(entity) {
            entity_commands.try_remove::<WindowFrameReprojectionRequested>();
        }
        match desired {
            Some(mut desired) => {
                desired.set_if_neq(DesiredWindowFrame(to));
            }
            None => {
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_insert(DesiredWindowFrame(to));
                }
            }
        }
        match moving.get(&entity) {
            // The member's target did not change; leave its presentation alone.
            None => {}
            Some(change) if change.snap => {
                match presented {
                    Some(mut presented) => {
                        if presented.0 != change.to {
                            presented.0 = change.to;
                        }
                    }
                    None => {
                        if let Ok(mut entity_commands) = commands.get_entity(entity) {
                            entity_commands.try_insert(PresentedWindowFrame(change.to));
                        }
                    }
                }
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_remove::<WindowFrameMotion>();
                }
            }
            Some(change) => {
                if presented.is_none()
                    && let Ok(mut entity_commands) = commands.get_entity(entity)
                {
                    entity_commands.try_insert(PresentedWindowFrame(change.from));
                }
                if let Ok(mut entity_commands) = commands.get_entity(entity) {
                    entity_commands.try_insert(WindowFrameMotion);
                }
            }
        }
    }
}

/// Holds historical intent for members that a missing upstream anchor prevented
/// Render from publishing.
///
/// A new hold records the revision already attached to the member. Existing
/// holds are left untouched: replacing one with the current render attempt would
/// make the historical desired frame look recoverable without a newly published
/// target.
fn hold_withheld_projection_members(
    windows: &mut ProjectedWindows<'_, '_>,
    snapshot: &EntityHashMap<render::RenderWindow>,
    target: &render::DesktopLayout,
    withheld: &EntityHashSet,
    commands: &mut Commands,
) {
    for &entity in withheld {
        if !snapshot.contains_key(&entity) || target.get(entity).is_some() {
            continue;
        }
        let Ok((_, _, _, _, _, _, _, revision, _, _, unavailable, floating, projection_held)) =
            windows.get_mut(entity)
        else {
            continue;
        };
        if floating || unavailable.is_some_and(WindowUnavailable::excludes_from_layout_projection) {
            continue;
        }
        if projection_held.is_none() {
            let revision = revision.map_or(0, |revision| revision.0);
            if let Ok(mut entity_commands) = commands.get_entity(entity) {
                entity_commands.try_insert(WindowFrameProjectionHold::new(revision));
            }
        }
    }
}

/// Renders each affected Space's target layout, diffs it against what the
/// windows currently present, and applies the difference.
///
/// Render owns the target: `DesiredWindowFrame` is only ever written from the
/// derived [`render::DesktopLayout`] here (or seeded from an observation at
/// spawn, and derived by the floating projection for floating windows). The
/// animation stage then advances the presented frames independently.
#[instrument(level = Level::DEBUG, skip_all)]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the render inputs are independent by design and the ordered pass keeps projection and its holds together"
)]
pub(crate) fn position_layout_windows(
    mut removed_observed_frames: RemovedComponents<ObservedWindowFrame>,
    changed_observed_frames: Query<(Entity, &ObservedWindowFrame), Changed<ObservedWindowFrame>>,
    repositioned: RepositionedWindows,
    workspaces: StableWorkspacePlacements,
    displays: DisplayViewports,
    active_displays: Query<Entity, With<ActiveDisplayMarker>>,
    mut params: ParamSet<(Windows, ProjectedWindows)>,
    config: Res<Config>,
    tabs_mode: Res<TabsRuntimeMode>,
    tabs_selection: Res<TabsSelectionState>,
    mut version: Local<u64>,
    mut commands: Commands,
) {
    // A component removal is not a change event for queries above. The owning
    // strip must still reproject in the frame after reconcile withdraws an
    // observation, because a blocked column may have been using its observed
    // width as the only trusted anchor for every following column.
    let removed_observed_frames = removed_observed_frames.read().collect::<EntityHashSet>();
    // A changed observation only needs a reprojection when it stops being a
    // usable anchor. Ordinary readback changes remain presentation facts and do
    // not create extra layout/reconciliation rounds.
    let unavailable_observed_frames = changed_observed_frames
        .iter()
        .filter_map(|(entity, frame)| checked_frame_size(frame.0).is_none().then_some(entity))
        .collect::<EntityHashSet>();
    let repositioned_entities = repositioned.iter().collect::<EntityHashSet>();
    // A configuration reload can change a column's window viewport (the Column
    // Tabs bar height and side come from `column_tabs`), so every strip macOS is
    // showing reprojects in the frame the new configuration first appears in.
    // The bar planner runs after this system, so a bar can never be drawn against
    // a viewport its windows were not projected against.
    let config_changed = config.is_changed();
    let tabs_projection_changed = tabs_mode.is_changed() || tabs_selection.is_changed();
    let tabs_target_display = if tabs_projection_changed {
        active_displays.single().ok()
    } else {
        None
    };
    if repositioned_entities.is_empty()
        && removed_observed_frames.is_empty()
        && unavailable_observed_frames.is_empty()
        && tabs_target_display.is_none()
        && !config_changed
    {
        return;
    }
    // A `ParamSet`, not two parameters: the focus reader conflicts with the
    // projected windows it renders (both touch `Position` / the frame
    // projections, one read and one write).
    let focus = {
        let focus = params.p0();
        focus.focused().map(|(_, entity)| entity)
    };
    // A reprojection request is one-shot. Any request that does not produce a
    // member in a rendered target is orphaned (the window became floating,
    // unavailable, or left its strip), so clear it after the target pass rather
    // than letting the work query scan it forever.
    let mut rendered_entities = EntityHashSet::default();
    // A request can survive a render attempt because an upstream observed
    // anchor is still missing. Preserve those members until recovery produces a
    // target; only requests that are genuinely outside every rendered/owning
    // projection are orphans.
    let mut awaiting_anchor = EntityHashSet::default();
    let mut held_projection_requests = EntityHashSet::default();
    for (strip_entity, strip, Position(strip_position), scrolling, child_of, active, visible) in
        &workspaces
    {
        // The strip's own position is the offset: a gesture edits it directly,
        // so nothing is added on top here.
        let offset = *strip_position;
        let swiping = scrolling.is_some();
        let members = strip.all_windows();
        let observed_anchor_removed = members
            .iter()
            .any(|entity| removed_observed_frames.contains(entity));
        let observed_anchor_unavailable = members
            .iter()
            .any(|entity| unavailable_observed_frames.contains(entity));
        let tabs_rerender = tabs_target_display
            .is_some_and(|display| child_of.parent() == display && active && visible)
            || (config_changed && active && visible);
        if !tabs_rerender
            && !observed_anchor_removed
            && !observed_anchor_unavailable
            && !members
                .iter()
                .any(|entity| repositioned_entities.contains(entity))
        {
            continue;
        }
        let Ok((display, dock)) = displays.get(child_of.parent()) else {
            continue;
        };
        let viewport = display.viewport(dock, &config);
        if checked_frame_size(viewport).is_none() {
            continue;
        }

        let center_narrow_items = *tabs_mode == TabsRuntimeMode::Enabled;
        let mut windows = params.p1();
        let snapshot = render_snapshot(&mut windows, &members, center_narrow_items);
        let withheld = strip.projection_withheld_members(
            &|entity| snapshot.get(&entity).map(|window| window.frame),
            &|entity| {
                snapshot
                    .get(&entity)
                    .and_then(|window| window.observed_frame)
            },
        );
        awaiting_anchor.extend(withheld.iter().copied());
        let next_version = version.wrapping_add(1);
        *version = next_version;
        let target = render::render_desktop_layout(
            strip_entity,
            strip,
            focus,
            &tabs_selection,
            offset,
            config.position_mode(),
            viewport,
            swiping,
            center_narrow_items,
            &snapshot,
            &config,
            next_version,
        );
        trace!(
            space_id = ?strip.id(),
            version = target.version(),
            members = target.len(),
            "rendered a desktop layout target"
        );
        rendered_entities.extend(target.entries().map(|(entity, _)| entity));

        for &entity in &members {
            if target.get(entity).is_some() || !snapshot.contains_key(&entity) {
                continue;
            }
            let Ok((_, _, _, _, _, _, _, _, _, _, unavailable, floating, projection_hold)) =
                windows.get(entity)
            else {
                continue;
            };
            if !floating
                && !unavailable.is_some_and(WindowUnavailable::excludes_from_layout_projection)
                && projection_hold.is_some()
            {
                held_projection_requests.insert(entity);
            }
        }
        let current = presented_frames(&mut windows, &members);
        let changes = diff::diff_desktop_layout(&current, &target);
        apply_frame_changes(&mut windows, &target, &changes, &mut commands, next_version);
        hold_withheld_projection_members(
            &mut windows,
            &snapshot,
            &target,
            &withheld,
            &mut commands,
        );
    }
    for entity in repositioned_entities.difference(&rendered_entities) {
        if awaiting_anchor.contains(entity) || held_projection_requests.contains(entity) {
            continue;
        }
        commands
            .entity(*entity)
            .try_remove::<WindowFrameReprojectionRequested>();
    }
}

#[cfg(test)]
impl LayoutStrip {
    /// Historical layout fixtures supplied widths as frames. Translate
    /// those inputs to explicit intent so these tests continue testing
    /// positioning/height behavior without retaining a production writer.
    ///
    /// This must stay in this module: it needs `sync_height_items`, which is
    /// `pub(super)` in `src/ecs/height_intent.rs` and therefore invisible to
    /// `crate::tests`. It is `#[cfg(test)]`, so no release build carries it.
    pub(crate) fn fixture_relative_positions<W>(
        &self,
        height: i32,
        frame: &W,
    ) -> std::vec::IntoIter<(Entity, IRect)>
    where
        W: Fn(Entity) -> Option<IRect>,
    {
        let mut strip = self.clone();
        while strip.column_states.len() < strip.columns.len() {
            strip.column_states.push_back(ColumnState::default());
        }
        for (column, state) in strip.columns.iter().zip(&mut strip.column_states) {
            if let Some(size) = column
                .window_iter()
                .filter_map(frame)
                .find_map(checked_frame_size)
            {
                state.width = WidthIntent::Absolute(f64::from(size.x));
            } else {
                state.width = WidthIntent::Absolute(1.0);
            }
        }
        strip.sync_height_items();
        strip
            .relative_positions(height, frame)
            .collect::<Vec<_>>()
            .into_iter()
    }
}
