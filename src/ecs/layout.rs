#[path = "height_intent.rs"]
mod height;
#[cfg(test)]
pub(crate) use height::HeightConstraint;
#[cfg(test)]
pub use height::HeightPolicy;
pub use height::{ColumnHeightProjection, StackItemId};

#[path = "layout_intent.rs"]
mod intent;
use height::{native_height_constraint, pinned_height_constraint};
pub use intent::{
    ColumnId, ColumnState, EffectiveColumnWidth, WidthConstraint, WidthIntent,
    WidthProjectionBlocked, native_width_constraint, pinned_width_constraint, project_column_width,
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
use bevy::ecs::system::{Commands, Local, ParamSet, Populated, Query, Res, ResMut, Single};
use bevy::math::IRect;
use bevy::time::{Time, Timer, TimerMode};
use spool_shared_types::commands::Placement;
use spool_shared_types::windowset::ColumnKind;
use std::collections::{HashMap, VecDeque};
use stdext::function_name;
use tracing::{Level, debug, info, instrument, trace, warn};

use crate::column_tabs::{ColumnDefaultMode, ColumnMode, column_extent, resolve_column_mode};
use crate::config::Config;
use crate::config::column_tabs::TabsBarPosition;
use crate::ecs::params::Windows;
use crate::ecs::participation;
use crate::ecs::window_frame::{
    WindowFrameProjectionHold, WindowFrameProjectionRevision, WindowFrameReprojectionRequested,
    checked_frame_size, checked_window_frame,
};
use crate::ecs::workspace::{PendingSpaceDestruction, WindowSpaceReassignmentPending};
use crate::ecs::{
    ActiveDisplayMarker, ActiveWorkspaceMarker, Bounds, ColumnScrolling, DesiredWindowFrame,
    DockPosition, EnsureVisibleMarker, Floating, Initializing, LayoutPosition,
    NativeWindowSizeRange, ObservedWindowFrame, Position, PresentedWindowFrame,
    ReshuffleAroundMarker, Scrolling, StripOffset, Tiling, WindowFrameMotion,
};
use crate::errors::{Error, Result};
use crate::manager::{Display, Origin, Size, Window, WindowManager, WindowSizeRangeObservation};
use crate::platform::{WinID, WorkspaceId};
use crate::util::round_px;

use super::column_tabs_presentation::TabsSelectionState;
use super::native_space::VisibleNativeSpaceMarker;
use super::reconcile::WindowUnavailable;
use super::{diff, membership, render};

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
        Has<Tiling>,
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
        Option<Ref<'static, ActiveWorkspaceMarker>>,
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
    ),
>;

type EnsureVisibleMarkers<'w, 's> = Query<
    'w,
    's,
    (Entity,),
    (
        With<EnsureVisibleMarker>,
        Without<WindowSpaceReassignmentPending>,
        Without<super::tiled_visibility::ParkedTile>,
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
        app.init_resource::<NativeSizeEvidenceLedger>();
        app.add_systems(
            Update,
            (
                // Wait for finish_setup before tiling: until then every window
                // sits in the active strip regardless of its real display.
                (
                    super::window_frame::apply_window_frame_requests,
                    super::tiled_visibility::release_detached,
                    refresh_native_window_size_ranges,
                    sync_tabs_chrome,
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
                    super::tiled_visibility::finish_restore,
                    position_layout_strips,
                    position_layout_windows,
                )
                    .chain()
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

/// Why one refresh produced no accepted native size declaration.
///
/// The three causes need different operator responses, so the state must not be
/// collapsed into a single "still unknown": a missing record means the
/// `WindowServer` had nothing for the window, a malformed record means it had
/// something unusable, and a failed query means no window was read at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeSizeGap {
    Missing,
    Unusable,
    QueryFailed,
}

/// How often a persistent gap is reported again, counted in refreshes.
///
/// At the 2s refresh interval this is 4s, 20s, 2min and 20min: enough to see a
/// stuck window without turning the refresh loop into a log stream. A gap that
/// outlives the ladder stays silent until its cause changes; the state itself
/// remains readable in `space layout inspect --show presentation`.
const NATIVE_SIZE_GAP_LOG_REFRESHES: [u32; 4] = [2, 10, 60, 600];

/// One tracked window's non-usable native-size state.
#[derive(Clone, Copy, Debug)]
enum NativeSizeReport {
    /// A usable declaration was accepted: the steady state, silent.
    Declared,
    /// The window declares no constraint package. Reported once on entry.
    Undeclared,
    /// No usable answer yet. `reported` counts how much of
    /// [`NATIVE_SIZE_GAP_LOG_REFRESHES`] this streak has already spent.
    Gap {
        kind: NativeSizeGap,
        refreshes: u32,
        reported: usize,
    },
}

/// Bounded, transition-only reporting for windows whose native size record is
/// not usable. One entry per tracked window; entries for windows that are no
/// longer tracked are dropped, so the ledger cannot grow without bound.
#[derive(bevy::ecs::resource::Resource, Default)]
pub(crate) struct NativeSizeEvidenceLedger {
    reports: HashMap<WinID, NativeSizeReport>,
}

impl NativeSizeEvidenceLedger {
    /// Why this window still has no usable answer, and for how many consecutive
    /// refreshes. `None` means an accepted declaration is recorded, so nothing is
    /// stuck for this window.
    ///
    /// Only the regression suite reads this today; the operator-facing record is
    /// the bounded `INFO` ladder this ledger emits.
    #[cfg(test)]
    pub(crate) fn gap(&self, window_id: WinID) -> Option<(NativeSizeGap, u32)> {
        match self.reports.get(&window_id) {
            Some(NativeSizeReport::Gap {
                kind, refreshes, ..
            }) => Some((*kind, *refreshes)),
            Some(NativeSizeReport::Declared | NativeSizeReport::Undeclared) | None => None,
        }
    }

    fn retain_tracked(&mut self, window_ids: &[WinID]) {
        if self.reports.len() <= window_ids.len() {
            return;
        }
        self.reports
            .retain(|window_id, _| window_ids.contains(window_id));
    }

    /// One refresh produced no usable answer. The first refresh of a streak is
    /// silent (a single miss is ordinary); the streak is then reported on the
    /// ladder in [`NATIVE_SIZE_GAP_LOG_REFRESHES`].
    fn observe_gap(&mut self, window_id: WinID, gap: NativeSizeGap) {
        let report = self
            .reports
            .entry(window_id)
            .or_insert(NativeSizeReport::Gap {
                kind: gap,
                refreshes: 0,
                reported: 0,
            });
        match report {
            NativeSizeReport::Gap {
                kind,
                refreshes,
                reported,
            } => {
                if *kind != gap {
                    // A different cause is news on its own.
                    *kind = gap;
                    *refreshes = 0;
                    *reported = 0;
                }
                *refreshes = refreshes.saturating_add(1);
            }
            NativeSizeReport::Declared | NativeSizeReport::Undeclared => {
                *report = NativeSizeReport::Gap {
                    kind: gap,
                    refreshes: 1,
                    reported: 0,
                };
            }
        }
        let NativeSizeReport::Gap {
            kind,
            refreshes,
            reported,
        } = report
        else {
            return;
        };
        let due = NATIVE_SIZE_GAP_LOG_REFRESHES
            .get(*reported)
            .is_some_and(|threshold| *refreshes >= *threshold);
        if !due {
            return;
        }
        let refreshes = *refreshes;
        let kind = *kind;
        *reported += 1;
        info!(
            window_id,
            ?kind,
            refreshes,
            "still no usable native size constraint; the window keeps its own frame"
        );
    }

    /// One refresh produced an accepted answer. Leaving a gap or an undeclared
    /// record is reported once, with the answer that ended it.
    fn observe_answer(&mut self, window_id: WinID, answer: NativeWindowSizeRange) {
        let previous = self.reports.insert(
            window_id,
            if matches!(answer, NativeWindowSizeRange::Undeclared) {
                NativeSizeReport::Undeclared
            } else {
                NativeSizeReport::Declared
            },
        );
        // Only transitions report. A steady state is silent however long it
        // lasts, so this refresh can never become a log stream.
        match previous {
            Some(NativeSizeReport::Gap {
                kind, refreshes, ..
            }) => info!(
                window_id,
                ?kind,
                refreshes,
                ?answer,
                "native size constraints recovered"
            ),
            Some(NativeSizeReport::Undeclared) => {
                if !matches!(answer, NativeWindowSizeRange::Undeclared) {
                    info!(
                        window_id,
                        ?answer,
                        "the window now declares native size constraints"
                    );
                }
            }
            None | Some(NativeSizeReport::Declared) => {
                if matches!(answer, NativeWindowSizeRange::Undeclared) {
                    info!(
                        window_id,
                        "the window declares no native size constraints; the column keeps the window's own size"
                    );
                }
            }
        }
    }
}

/// Refreshes `WindowServer`'s declared outer-frame limits without making a native
/// read on every layout tick. A failed read keeps the previous observation, and
/// a record that never becomes usable is reported on a bounded ladder instead of
/// silently retrying forever.
fn refresh_native_window_size_ranges(
    time: Res<Time>,
    manager: Res<WindowManager>,
    mut windows: Query<(Entity, &Window, &mut NativeWindowSizeRange)>,
    mut ledger: ResMut<NativeSizeEvidenceLedger>,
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
    ledger.retain_tracked(&window_ids);
    let ranges = match manager.window_size_ranges(&window_ids) {
        Ok(ranges) => ranges,
        Err(error) => {
            debug!(%error, "unable to refresh native size constraints");
            for window_id in window_ids {
                ledger.observe_gap(window_id, NativeSizeGap::QueryFailed);
            }
            return;
        }
    };
    for (_, window, mut previous) in &mut windows {
        let window_id = window.id();
        let Some(observation) = ranges.get(&window_id) else {
            // A missing native record is not an answer. Keep a prior accepted
            // declaration; an initial miss remains Unknown and is retried, and
            // the gap is reported on the bounded ladder.
            ledger.observe_gap(window_id, NativeSizeGap::Missing);
            continue;
        };
        let next = match observation {
            WindowSizeRangeObservation::Bounded(range) => NativeWindowSizeRange::Known(*range),
            WindowSizeRangeObservation::Unbounded => NativeWindowSizeRange::KnownUnbounded,
            WindowSizeRangeObservation::Undeclared => NativeWindowSizeRange::Undeclared,
            WindowSizeRangeObservation::Unusable => {
                // A malformed record cannot revoke a previously accepted native
                // declaration. Keep it and retry on the next refresh.
                ledger.observe_gap(window_id, NativeSizeGap::Unusable);
                continue;
            }
        };
        if previous.set_if_neq(next) {
            debug!(window_id, ?next, "updated native window size range");
        }
        ledger.observe_answer(window_id, next);
    }
}

/// Projects each column's native outer-frame limits into the strip's slot
/// coordinates. The original width intent is never edited; only the effective
/// width is constrained.
fn sync_window_width_constraints(
    windows: Query<(
        &Window,
        Option<&NativeWindowSizeRange>,
        Option<&super::Bounds>,
    )>,
    mut strips: Query<&mut LayoutStrip, Without<Window>>,
) {
    for mut strip in &mut strips {
        let columns = strip
            .columns()
            .enumerate()
            .filter_map(|(index, column)| {
                Some((
                    strip.column_state(index)?.id,
                    column
                        .items()
                        .iter()
                        .filter_map(|item| item.representative(None))
                        .collect::<Vec<_>>(),
                ))
            })
            .collect::<Vec<_>>();
        let mut changed = false;
        for (column_id, members) in columns {
            let constraints = members
                .into_iter()
                .filter_map(|entity| {
                    let Ok((window, range, bounds)) = windows.get(entity) else {
                        return Some(WidthConstraint::Unsupported);
                    };
                    match range {
                        Some(NativeWindowSizeRange::Known(range)) => Some(native_width_constraint(
                            f64::from(range.min.x),
                            f64::from(range.max.x),
                            f64::from(window.padding().horizontal),
                        )),
                        Some(NativeWindowSizeRange::KnownUnbounded) => None,
                        // The window declares nothing about its limits, so the one
                        // size the slot may claim is the size the window already
                        // has. Pinning the slot to it keeps the column honest: the
                        // published frame reproduces the window's own size instead
                        // of resizing it on an inferred bound (ADR 0032).
                        Some(NativeWindowSizeRange::Undeclared) => Some(
                            bounds
                                .and_then(|bounds| pinned_width_constraint(bounds.0.x))
                                .unwrap_or(WidthConstraint::Unsupported),
                        ),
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
    windows: Query<(
        &Window,
        Option<&NativeWindowSizeRange>,
        Option<&super::Bounds>,
    )>,
    mut strips: Query<&mut LayoutStrip, Without<Window>>,
) {
    for mut strip in &mut strips {
        let mut items = Vec::new();
        for column in strip.columns() {
            for item in column.items() {
                if let Some(representative) = item.representative(None) {
                    items.push((item.id(), representative));
                }
            }
        }
        let mut changed = false;
        for (item_id, entity) in items {
            let combined = windows
                .get(entity)
                .ok()
                .and_then(|(window, range, bounds)| match range.as_ref()? {
                    NativeWindowSizeRange::Known(range) => native_height_constraint(
                        range.min.y,
                        range.max.y,
                        window.padding().vertical,
                    ),
                    // A record that declares no constraints states no vertical
                    // bound either, so the only height the column may claim is
                    // the one the window already has (ADR 0032).
                    NativeWindowSizeRange::Undeclared => {
                        bounds.and_then(|bounds| pinned_height_constraint(bounds.0.y))
                    }
                    // Unknown evidence contributes no trusted height interval.
                    // Any real projection error remains scoped to this column at
                    // the render and commit gates.
                    NativeWindowSizeRange::KnownUnbounded | NativeWindowSizeRange::Unknown => None,
                });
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
    placement: super::params::LayoutPlacement,
    config: Res<Config>,
) {
    let entity = *focused;
    if placement.windows.get(entity).is_none() {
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
        &|candidate| placement.height_eligible(candidate),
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
    placement: super::params::LayoutPlacement,
    config: Res<Config>,
) {
    for (mut strip, parent) in &mut strips {
        let Ok((display, dock)) = displays.get(parent.parent()) else {
            continue;
        };
        let viewport = display.viewport(dock, &config).height();
        let mut changed = false;
        for index in 0..strip.len() {
            // A clamp bounds a stored offset; it never aims a target. So it
            // reads the retained membership: while a member's native Space
            // membership is frozen, the published set is empty, and clamping to
            // it would zero an offset nothing could re-derive afterwards.
            let target = strip.clamped_scroll_offset(index, Some(viewport), &|candidate| {
                placement.height_member(candidate, super::params::HeightMembership::Retained)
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

/// Publishes the configured Column Tabs chrome to every strip.
///
/// The chrome is layout state, not a render argument: frames, column positions,
/// the scroll range, reveal and the bar overlay all read it from the strip, so a
/// reload that moves or resizes the bar reprojects every strip macOS is showing
/// once and every reader sees the same new geometry
/// ([ADR 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)).
/// An invisible Space keeps its stored layout unchanged until it is shown.
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn sync_tabs_chrome(config: Res<Config>, mut strips: Query<&mut LayoutStrip>) {
    let preferences = config.column_tabs();
    let chrome = TabsChrome::new(
        preferences.bar_width_points(),
        preferences.bar_position,
        config.column_default_mode(),
    );
    for mut strip in &mut strips {
        if strip.bypass_change_detection().set_tabs_chrome(chrome) {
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

/// One logical window item: one entry in a column's ordered item list.
///
/// An item's identity (`id`) is stable across focus changes, native tab
/// switches, and structural edits. What backs the item — one native window, or
/// an App-owned native tab group — is private here. Layout, render, focus, the
/// bars, and scripts see one item with one current representative regardless.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowItem {
    id: StackItemId,
    /// The backing windows, in their native order. `members[0]` is the
    /// remembered member; [`Self::representative`] resolves the current one.
    members: Vec<Entity>,
    /// This item's authored share of its column's content height. It lives on
    /// the item it measures, so moving, stacking, splitting, or regrouping the
    /// item carries the authored value along instead of re-deriving which item
    /// is which afterwards.
    weight: f64,
    /// Revision of this item's authored height intent. Advances only when the
    /// weight is actually edited (ADR 0011).
    height_intent_revision: u64,
    /// Native outer-frame height limits, already converted to padded slot
    /// points. An observation used by projection, never authored intent.
    native_height_constraint: Option<height::HeightConstraint>,
}

impl WindowItem {
    /// One item backed by exactly one native window.
    pub fn single(entity: Entity) -> Self {
        Self::with_members(vec![entity])
    }

    /// One item backed by `members`, in their given order.
    fn with_members(members: Vec<Entity>) -> Self {
        Self {
            id: StackItemId::allocate(),
            members,
            weight: 1.0,
            height_intent_revision: 0,
            native_height_constraint: None,
        }
    }

    /// One item backed by `members` in their native order, first occurrence
    /// winning. `None` when there is no member.
    pub fn group(members: &[Entity]) -> Option<Self> {
        let members = dedup_entities(members);
        (!members.is_empty()).then(|| Self::with_members(members))
    }

    /// The stable identity of this item, independent of which backing window
    /// currently represents it.
    pub fn id(&self) -> StackItemId {
        self.id
    }

    /// The backing windows, selected member first. A membership read for
    /// platform tracking, never a per-mode branch for upper layers.
    pub fn members(&self) -> &[Entity] {
        &self.members
    }

    /// This item's authored share of its column's content height. `1.0` is the
    /// equal-share default.
    pub fn weight(&self) -> f64 {
        self.weight
    }

    /// Revision of this item's authored height intent.
    pub fn height_intent_revision(&self) -> u64 {
        self.height_intent_revision
    }

    /// The native height interval observed for this item's representative, in
    /// padded slot points. `None` when no trusted interval is known.
    pub fn native_height_constraint(&self) -> Option<height::HeightConstraint> {
        self.native_height_constraint
    }

    /// Records a new authored weight and advances the item's height intent
    /// revision. Callers validate the weight and check for revision exhaustion
    /// first, so a refused edit leaves the item untouched.
    pub(crate) fn set_authored_weight(&mut self, weight: f64) {
        self.weight = weight;
        self.height_intent_revision = self.height_intent_revision.saturating_add(1);
    }

    /// Replaces the native height observation. Never touches authored intent.
    pub(crate) fn set_native_height_constraint(
        &mut self,
        constraint: Option<height::HeightConstraint>,
    ) {
        self.native_height_constraint = constraint;
    }

    /// The window this item currently presents: the focused member when it
    /// belongs to this item, otherwise the remembered first member.
    pub fn representative(&self, focused: Option<Entity>) -> Option<Entity> {
        representative_member(&self.members, focused)
    }

    /// Whether `entity` backs this item, selected or dormant.
    pub fn contains(&self, entity: Entity) -> bool {
        self.members.contains(&entity)
    }

    /// Every backing window, in native order.
    pub fn window_iter(&self) -> impl DoubleEndedIterator<Item = Entity> + '_ {
        self.members.iter().copied()
    }

    /// Whether more than one native window backs this item, which only the
    /// platform's tab-group tracking cares about.
    pub(crate) fn is_tab_group(&self) -> bool {
        self.members.len() > 1
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Records the current selection: `entity` becomes the remembered first
    /// member. Only affects this item's backing order.
    pub(crate) fn move_to_front(&mut self, entity: Entity) {
        if let Some(position) = self.members.iter().position(|member| *member == entity) {
            self.members.swap(0, position);
        }
    }

    /// Gives the item a fresh identity after it was divided into two items.
    pub(crate) fn fresh_identity(&mut self) {
        self.id = StackItemId::allocate();
    }

    /// Replaces the backing membership while keeping the item's identity.
    /// Used by the regroup paths, so the item keeps its authored height state
    /// through the membership change; an empty list is ignored.
    pub(crate) fn rebind(&mut self, members: &[Entity]) {
        let members = dedup_entities(members);
        if !members.is_empty() {
            self.members = members;
        }
    }

    /// Drops one backing window, keeping the item's identity. Returns whether
    /// the item still has a member.
    pub(crate) fn without_member(&mut self, entity: Entity) -> bool {
        self.members.retain(|member| *member != entity);
        !self.members.is_empty()
    }
}

/// The one resolver for "which backing member represents an item".
///
/// The confirmed focus wins when it is one of the item's members; otherwise the
/// remembered selection (`members[0]`) stands. An empty item has no
/// representative. This is the only place a `members.first()` selection read lives.
pub(crate) fn representative_member(members: &[Entity], focused: Option<Entity>) -> Option<Entity> {
    focused
        .filter(|entity| members.contains(entity))
        .or_else(|| members.first().copied())
}

/// One panel of a `LayoutStrip`: an ordered list of logical window items, top
/// to bottom.
///
/// A single window is a one-item column, and an App-owned native tab group is
/// one item too, so there is no separate single-window or native-tab column
/// mode. Presentation (Stack versus Column Tabs) follows from the content, not
/// from the type.
///
/// The column's identity and intent ([`ColumnState`]) live here, beside the
/// items, so a structural edit that moves a column moves its intent in the same
/// value. There is no parallel container aligned by position and therefore no
/// pair of edits that must agree; see ADR 0028.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    state: ColumnState,
    items: Vec<WindowItem>,
}

impl Column {
    /// A column holding one single-window item and fresh column intent.
    pub fn single(entity: Entity) -> Self {
        Self {
            state: ColumnState::default(),
            items: vec![WindowItem::single(entity)],
        }
    }

    /// A column from an existing intent state and items. An empty list is not a
    /// column, so the identity is refused rather than published itemless.
    fn with_state(state: ColumnState, items: Vec<WindowItem>) -> Option<Self> {
        let mut items = items;
        items.retain(|item| !item.is_empty());
        (!items.is_empty()).then_some(Self { state, items })
    }

    /// The column's items, top to bottom. This is the only item list the upper
    /// layers read, and the only place a logical item or its height intent is
    /// stored.
    pub fn items(&self) -> &[WindowItem] {
        &self.items
    }

    /// This column's identity, width intent, height policy, and revisions.
    pub fn state(&self) -> &ColumnState {
        &self.state
    }

    pub(crate) fn state_mut(&mut self) -> &mut ColumnState {
        &mut self.state
    }

    /// Appends items below this column's last item, keeping identity and intent.
    fn append_items(&mut self, mut items: Vec<WindowItem>) {
        self.items.append(&mut items);
    }

    /// Splits the item at `item_index` out into a column of its own. The
    /// remainder keeps this column's identity and intent; the returned column
    /// gets a fresh `ColumnId` with this column's width configuration. `None`
    /// when the index names no item or the split would leave this column empty.
    fn split_item(&mut self, item_index: usize) -> Option<Self> {
        if self.items.len() < 2 || item_index >= self.items.len() {
            return None;
        }
        let item = self.items.remove(item_index);
        Some(Self {
            state: self.state.split(),
            items: vec![item],
        })
    }

    /// Drops every backing occurrence of `entity`, keeping this column's
    /// identity and intent. Returns whether the column has no item left.
    fn remove_member(&mut self, entity: Entity) -> bool {
        for item in &mut self.items {
            item.without_member(entity);
        }
        self.items.retain(|item| !item.is_empty());
        if self.items.is_empty() {
            return true;
        }
        // A removed configuration source can no longer speak for this column.
        if self.state.config_source == Some(entity) {
            self.state.config_source = None;
            self.state.configured_width = None;
        }
        false
    }

    /// Whether this column's windows are exactly `group`, in native order.
    fn backs_exactly(&self, group: &[Entity]) -> bool {
        self.window_iter().eq(group.iter().copied())
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// The window that represents the panel: the first item's current
    /// representative, so focus inside a later item never moves the column's
    /// identity.
    pub fn representative(&self, focused: Option<Entity>) -> Option<Entity> {
        self.items
            .first()
            .and_then(|item| item.representative(focused))
    }

    /// Every window backing this column, selected members first per item.
    pub fn window_iter(&self) -> impl DoubleEndedIterator<Item = Entity> + '_ {
        self.items.iter().flat_map(WindowItem::window_iter)
    }

    /// The item at `index`, or the last item's representative when the index
    /// exceeds the item count.
    pub fn representative_at_or_last(
        &self,
        index: usize,
        focused: Option<Entity>,
    ) -> Option<Entity> {
        self.items
            .get(index)
            .or_else(|| self.items.last())
            .and_then(|item| item.representative(focused))
    }

    /// The position of an entity's item within this column.
    pub fn position_of(&self, entity: Entity) -> Option<usize> {
        self.items.iter().position(|item| item.contains(entity))
    }

    /// The item backed by `entity`, selected or dormant.
    pub(crate) fn item_containing(&self, entity: Entity) -> Option<&WindowItem> {
        self.items.iter().find(|item| item.contains(entity))
    }

    /// The item backed by `entity`, for a structural edit of that item.
    #[cfg(test)]
    pub(crate) fn item_containing_mut(&mut self, entity: Entity) -> Option<&mut WindowItem> {
        self.items.iter_mut().find(|item| item.contains(entity))
    }

    /// Takes the item list out of this column, for a structural edit that
    /// rebuilds it.
    pub(crate) fn take_items(self) -> Vec<WindowItem> {
        self.items
    }

    pub(crate) fn items_mut(&mut self) -> &mut Vec<WindowItem> {
        &mut self.items
    }

    /// Records the selection memory for the item `entity` belongs to. Native tab
    /// order itself is untouched: only the remembered representative moves.
    pub(crate) fn move_to_front(&mut self, entity: Entity) {
        if let Some(item) = self.items.iter_mut().find(|item| item.contains(entity)) {
            item.move_to_front(entity);
        }
    }

    /// Swaps the item at `left` with the item at `right`.
    pub(crate) fn swap_items(&mut self, left: usize, right: usize) {
        if left != right && left < self.items.len() && right < self.items.len() {
            self.items.swap(left, right);
        }
    }

    /// Pushes `item` onto the bottom of this column.
    #[cfg(feature = "lua")]
    pub(crate) fn push_item(&mut self, item: WindowItem) {
        self.items.push(item);
    }

    /// The presentation kind, derived from the item count. A native tab group is
    /// one item, so it never becomes a third column kind.
    pub(crate) fn kind(&self) -> ColumnKind {
        if self.items.len() == 1 {
            ColumnKind::Single
        } else {
            ColumnKind::Stack
        }
    }

    /// Test-only constructor: a column from items, panicking on an empty list.
    #[cfg(test)]
    pub(crate) fn of_items(items: Vec<WindowItem>) -> Self {
        Self::with_state(ColumnState::default(), items)
            .expect("a test column needs at least one item")
    }

    /// Test-only structural view: each item's backing entities in order.
    #[cfg(test)]
    pub(crate) fn member_groups(&self) -> Vec<Vec<Entity>> {
        self.items
            .iter()
            .map(|item| item.members().to_vec())
            .collect()
    }
}

/// The author-edit identity one window frame write is bound to.
///
/// Every field is named on purpose. Several of them are revisions of the same
/// shape, and this type answers ADR 0011's question — "is this round still bound
/// to the edit it was issued for?" — so a tuple would let two adjacent `u64`s be
/// swapped by position. Such a swap is invisible to the compiler and makes one
/// unanswered edit answer for another; named fields make each question read one
/// field, and [`Self::resolves_a_newer_width_than`] /
/// [`Self::edits_a_newer_item_height_than`] are the only readers of the two
/// revisions that must never be confused.
///
/// `LayoutStrip` is the only producer: [`LayoutStrip::intent_ticket`] for the edit
/// identity, [`LayoutStrip::projected_intent_ticket`] when the caller also needs
/// the slot each dimension resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IntentTicket {
    /// The column this edit belongs to.
    pub(crate) column: ColumnId,
    /// `LayoutStrip::structure_revision` when the ticket was taken.
    pub(crate) structure: u64,
    /// The column's authored width revision (`ColumnState::intent_revision`).
    pub(crate) width: u64,
    /// The column's height revision (`ColumnState::height_revision`).
    ///
    /// Kept apart from [`Self::item_height`]: this one moves when any item of the
    /// column is re-shared, so keying an alignment on it would let one item's
    /// edit follow the display of an unrelated neighbour (ADR 0011).
    pub(crate) height: u64,
    /// The logical stack item (`WindowItem`) the window belongs to.
    pub(crate) item: StackItemId,
    /// That item's own height intent revision
    /// (`WindowItem::height_intent_revision`).
    pub(crate) item_height: u64,
    /// The width slot this edit resolves to under the strip's viewport, or `None`
    /// when it resolves to nothing at all.
    ///
    /// This is the *resolved slot*, not a revision: a viewport change re-resolves
    /// an unchanged edit to a different slot, and the alignment gate must judge
    /// that like an edit. External displacement never moves it.
    pub(crate) width_slot: Option<i32>,
    /// The height slot this edit resolves to, together with the cohort it was
    /// projected over. Absent for a ticket taken without asking for the
    /// projection.
    pub(crate) height_slot: Option<HeightSlot>,
}

/// The height one edit resolves to, over the cohort it was projected with.
///
/// The cohort is part of the value: an item leaving or rejoining the projection
/// changes what the same revision means, so a projection captured before that
/// change must not be reused afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeightSlot {
    viewport: Option<i32>,
    participants: Vec<StackItemId>,
    slot: i32,
}

impl IntentTicket {
    /// Whether `self` is a different edit than `previous` inside the same column.
    ///
    /// A ticket from another column is never "newer": each column owns its own
    /// revision counters, so comparing across columns answers nothing.
    pub(crate) fn newer_than(&self, previous: &Self) -> bool {
        self.column == previous.column && self != previous
    }

    /// Whether the width this edit resolves to differs from the width `previous`
    /// resolved to: the gate for letting the authored width follow the display.
    ///
    /// It compares the resolved slot rather than the authored revision, so a
    /// viewport change re-resolving the same edit to a slot the window cannot
    /// reach is judged like an edit.
    pub(crate) fn resolves_a_newer_width_than(&self, previous: &Self) -> bool {
        self.newer_than(previous) && self.width_slot != previous.width_slot
    }

    /// Whether this edit carries a new authored height for its own stack item:
    /// the gate for letting an item's weight follow the display.
    ///
    /// Only the item's own revision counts, never the column's, so a sibling's
    /// height edit cannot align this window (ADR 0011).
    pub(crate) fn edits_a_newer_item_height_than(&self, previous: &Self) -> bool {
        self.newer_than(previous) && self.item_height != previous.item_height
    }

    /// Test-only constructor: an edit identity with no resolved height slot, so a
    /// test states exactly the facts its question is about.
    #[cfg(test)]
    pub(crate) fn test_identity(
        column: ColumnId,
        structure: u64,
        width: u64,
        height: u64,
        item: StackItemId,
        item_height: u64,
        width_slot: Option<i32>,
    ) -> Self {
        Self {
            column,
            structure,
            width,
            height,
            item,
            item_height,
            width_slot,
            height_slot: None,
        }
    }
}

/// `LayoutStrip` manages a horizontal strip of `Panel`s, where each panel can contain a single window or a stack of windows.
/// It provides methods for manipulating the arrangement and access to windows within the pane.
#[derive(Clone, Component, Debug, Default)]
pub struct LayoutStrip {
    id: WorkspaceId,
    /// The strip's columns, in order. Each column owns its own intent state, so
    /// this is the only structural collection: there is no second container to
    /// keep aligned by index (ADR 0028).
    columns: VecDeque<Column>,
    structure_revision: u64,
    viewport_width: Option<i32>,
    viewport_height: Option<i32>,
    inherited_width: WidthIntent,
    /// The horizontal chrome this strip's Tabs columns reserve beside their
    /// content. Configuration state, written by [`Self::set_tabs_chrome`], so
    /// every reader of a column's horizontal geometry reads one decision.
    tabs_chrome: TabsChrome,
}

/// The horizontal chrome a strip's Tabs columns reserve beside their window
/// content.
///
/// This is the *configuration* half of the column-extent rule
/// ([ADR 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)):
/// the mode half is [`LayoutStrip::mode_override`] plus [`resolve_column_mode`],
/// read through [`LayoutStrip::resolved_mode`]. A strip with no bar configured
/// keeps `bar_width` at zero, and then every column is its content width alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabsChrome {
    /// Bar width the column reserves when it presents in Tabs mode.
    bar_width: i32,
    /// Which side of the content the bar occupies.
    side: TabsBarPosition,
    /// The mode a column without an override starts in.
    default_mode: ColumnDefaultMode,
}

impl TabsChrome {
    /// The configured chrome: a bar width, the side it takes, and the mode a
    /// column without an override starts in.
    #[must_use]
    pub fn new(bar_width: i32, side: TabsBarPosition, default_mode: ColumnDefaultMode) -> Self {
        Self {
            bar_width: bar_width.max(0),
            side,
            default_mode,
        }
    }

    /// The width a Tabs column reserves beside its content.
    #[must_use]
    pub const fn bar_width(self) -> i32 {
        self.bar_width
    }

    /// Which side of the content the bar occupies.
    #[must_use]
    pub const fn side(self) -> TabsBarPosition {
        self.side
    }

    /// The mode a column without an override starts in.
    #[must_use]
    pub const fn default_mode(self) -> ColumnDefaultMode {
        self.default_mode
    }
}

/// One column's horizontal geometry: the window content width and the bar width
/// the column reserves beside it.
///
/// `content_width` is the column's resolved width intent; `bar_width` is the
/// configured bar when the column presents in Tabs mode and zero otherwise. Their
/// sum is the column's extent, which is what the strip lays columns out at and
/// what its scroll range measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnExtent {
    content_width: i32,
    bar_width: i32,
    side: TabsBarPosition,
}

impl ColumnExtent {
    /// The bar width this column reserves, or zero in Stack mode.
    #[must_use]
    pub const fn bar_width(self) -> i32 {
        self.bar_width
    }

    /// The path a caller takes to build one: the content width, the bar width the
    /// column reserves, and the configured side.
    #[must_use]
    pub const fn new(content_width: i32, bar_width: i32, side: TabsBarPosition) -> Self {
        Self {
            content_width,
            bar_width,
            side,
        }
    }

    /// `content_width + bar_width`, or `None` when the sum is unrepresentable.
    #[must_use]
    pub fn extent(self) -> Option<i32> {
        let extent = column_extent(i64::from(self.content_width), i64::from(self.bar_width))?;
        i32::try_from(extent).ok()
    }

    /// The content's left edge inside the column, once the bar takes its side.
    #[must_use]
    pub fn content_offset(self) -> Option<i32> {
        match self.bar_width {
            0 => Some(0),
            bar_width => match self.side {
                TabsBarPosition::Right => Some(0),
                TabsBarPosition::Left => 0_i32.checked_add(bar_width),
            },
        }
    }
}

struct ColumnLayoutAnchor<'a> {
    index: usize,
    column: &'a Column,
    /// The complete column slot's left edge in the strip's own coordinate space.
    slot_left: i32,
    /// The content's left edge in the strip's own coordinate space, with the bar's
    /// side already applied.
    content_left: i32,
    /// The window content width.
    content_width: i32,
    /// `content_width + bar_width`: the space this column occupies.
    extent: i32,
    /// The bar width this column reserves, or zero in Stack mode.
    bar_width: i32,
    /// The configured side a reserved bar takes.
    side: TabsBarPosition,
    width_ready: bool,
}

impl<'a> ColumnLayoutAnchor<'a> {
    fn placement(self) -> ColumnPlacement<'a> {
        ColumnPlacement {
            column: self.column,
            slot_left: self.slot_left,
            content_left: self.content_left,
            content_width: self.content_width,
            extent: self.extent,
            bar_width: self.bar_width,
            bar_side: (self.bar_width > 0).then_some(self.side),
        }
    }
}

/// One column's horizontal placement, as the strip lays columns out.
///
/// [`Self::slot_left`] and [`Self::extent`] are the complete column rectangle:
/// column positions, focus reveal and the strip's scroll range all measure that
/// one slot. The content fields are what a window frame and the bar's own
/// rectangle may read, and are deliberately separate so a left-side bar cannot
/// make a caller mistake the content's left edge for the slot's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnPlacement<'a> {
    /// The column itself.
    pub column: &'a Column,
    /// The complete column slot's left edge in the strip's own coordinate space.
    /// With a left-side Column Tabs bar this is the bar's left edge; otherwise it
    /// equals [`Self::content_left`].
    pub slot_left: i32,
    /// The content's left edge in the strip's own coordinate space.
    pub content_left: i32,
    /// The window content width.
    pub content_width: i32,
    /// The space the column occupies: content width plus its bar width.
    pub extent: i32,
    /// The bar width this column reserves, or zero in Stack mode.
    pub bar_width: i32,
    /// Which side the bar takes when the column reserves one.
    pub bar_side: Option<TabsBarPosition>,
}

impl LayoutStrip {
    pub fn new(id: WorkspaceId) -> Self {
        Self {
            id,
            columns: VecDeque::new(),
            ..Self::default()
        }
    }

    /// Every column's intent state, in column order.
    pub fn column_states(&self) -> impl Iterator<Item = &ColumnState> {
        self.columns.iter().map(Column::state)
    }
    /// The intent state of the column at `index`.
    pub fn column_state(&self, index: usize) -> Option<&ColumnState> {
        self.columns.get(index).map(Column::state)
    }
    /// The mode this column is explicitly pinned to, if any.
    ///
    /// `None` is not "unknown": it is the column deferring to the configured
    /// default mode, which may in turn derive the mode from the content.
    pub fn mode_override(&self, index: usize) -> Option<ColumnMode> {
        self.columns.get(index)?.state().mode_override
    }
    /// Pins `id` to `mode`, or clears the pin when `mode` is `None`.
    ///
    /// Returns whether the pin actually changed. The override lives in the
    /// column's own state, so it survives a reorder, a move within the strip, and
    /// a Space handover, which all move the whole column.
    pub fn set_mode_override(&mut self, id: ColumnId, mode: Option<ColumnMode>) -> Result<bool> {
        let column = self
            .columns
            .iter_mut()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let state = column.state_mut();
        if state.mode_override == mode {
            return Ok(false);
        }
        state.mode_override = mode;
        Ok(true)
    }
    pub fn column_id(&self, entity: Entity) -> Option<ColumnId> {
        self.columns
            .get(self.index_of(entity).ok()?)
            .map(|column| column.state.id)
    }
    pub fn structure_revision(&self) -> u64 {
        self.structure_revision
    }

    /// The edit identity of `entity`'s frame write: its column, both of the
    /// column's revisions, its logical item, that item's own revision, and the
    /// width slot the edit resolves to today.
    ///
    /// No height projection is performed, so this answers for every window in the
    /// strip, including one whose height cannot be projected at all.
    pub(crate) fn intent_ticket(&self, entity: Entity) -> Option<IntentTicket> {
        self.intent_ticket_at(self.index_of(entity).ok()?, entity)
    }

    /// [`Self::intent_ticket`] for a caller that already resolved the column
    /// index, so the membership scan happens once per ticket.
    fn intent_ticket_at(&self, index: usize, entity: Entity) -> Option<IntentTicket> {
        let column = self.column_state(index)?;
        let item = self.height_state(entity)?;
        Some(IntentTicket {
            column: column.id,
            structure: self.structure_revision,
            width: column.intent_revision,
            height: column.height_revision,
            item: item.id(),
            item_height: item.height_intent_revision(),
            width_slot: self
                .effective_column_width(index)
                .ok()
                .map(|width| width.slot),
            height_slot: None,
        })
    }

    /// The same ticket, plus the height slot the edit resolves to and the cohort
    /// it was projected over.
    ///
    /// `None` when either dimension cannot be projected: a captured projection is
    /// the evidence a gesture commits against, so a slot that does not exist is
    /// not evidence.
    pub(crate) fn projected_intent_ticket(
        &self,
        entity: Entity,
        eligible: &impl Fn(Entity) -> bool,
    ) -> Option<IntentTicket> {
        let index = self.index_of(entity).ok()?;
        let mut ticket = self.intent_ticket_at(index, entity)?;
        // A gesture commits against a resolved slot; without one there is no evidence.
        ticket.width_slot?;
        let viewport = self.height_viewport();
        let heights = self
            .effective_stack_heights_for(index, viewport, eligible)
            .ok()?;
        let slot = heights
            .iter()
            .find(|(id, _)| *id == ticket.item)
            .map(|(_, height)| height.slot)?;
        ticket.height_slot = Some(HeightSlot {
            viewport,
            participants: heights.iter().map(|(id, _)| *id).collect(),
            slot,
        });
        Some(ticket)
    }

    pub fn set_width_intent(&mut self, id: ColumnId, width: WidthIntent) -> Result<bool> {
        width.validate()?;
        let column = self
            .columns
            .iter_mut()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let state = column.state_mut();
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
        if let Some(column) = self.columns.iter_mut().find(|column| column.state.id == id) {
            let state = column.state_mut();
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
        let column = self
            .columns
            .iter_mut()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let state = column.state_mut();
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
        let column = self
            .columns
            .iter_mut()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let state = column.state_mut();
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
        let column = self
            .columns
            .iter_mut()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let state = column.state_mut();
        if state.native_constraints == constraints {
            return Ok(false);
        }
        state.native_constraints = constraints;
        Ok(true)
    }

    pub fn toggle_full_width(&mut self, id: ColumnId) -> Result<bool> {
        let column = self
            .columns
            .iter()
            .find(|column| column.state.id == id)
            .ok_or_else(|| Error::NotFound("column identity no longer exists".into()))?;
        let old = column.state.width;
        let restored = column.state.restore_width;
        let next = restored.unwrap_or(WidthIntent::ViewportRatio(1.0));
        let changed = self.set_width_intent(id, next)?;
        if let Some(column) = self.columns.iter_mut().find(|column| column.state.id == id) {
            column.state_mut().restore_width = if restored.is_some() { None } else { Some(old) };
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

    /// Publishes the configured Column Tabs chrome this strip lays columns out
    /// with, and reports whether it changed.
    ///
    /// The value is strip state rather than a per-caller argument so that frames,
    /// column positions, the scroll range, reveal, and the bar overlay all read
    /// one decision: a configuration reload that widens the bar moves every later
    /// column exactly once, for every reader
    /// ([ADR 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)).
    pub fn set_tabs_chrome(&mut self, chrome: TabsChrome) -> bool {
        if self.tabs_chrome == chrome {
            return false;
        }
        self.tabs_chrome = chrome;
        true
    }

    /// The Column Tabs chrome this strip currently lays columns out with.
    #[must_use]
    pub fn tabs_chrome(&self) -> TabsChrome {
        self.tabs_chrome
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
            .columns
            .get(index)
            .map(Column::state)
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

    /// The mode the column at `index` presents in, as the column-extent rule
    /// reads it.
    ///
    /// This is the single mode resolution for geometry: the column's own override,
    /// else the configured default, else — under `auto` — the column's own stack
    /// content against the strip's height viewport. A strip with no height
    /// viewport yet cannot answer the content question, so `auto` reports `Stack`
    /// and reserves no bar width until the viewport is known.
    #[must_use]
    pub fn resolved_mode(&self, index: usize, viewport_height: Option<i32>) -> ColumnMode {
        let default = self.tabs_chrome.default_mode();
        if let Some(mode) = self.mode_override(index) {
            return mode;
        }
        if let Some(mode) = default.fixed_mode() {
            return mode;
        }
        let Some(viewport_height) = viewport_height.filter(|height| *height > 0) else {
            return ColumnMode::Stack;
        };
        let Some(content_height) = self.retained_stack_content_height(index, Some(viewport_height))
        else {
            return ColumnMode::Stack;
        };
        resolve_column_mode(
            None,
            default,
            i64::from(content_height),
            i64::from(viewport_height),
        )
    }

    /// The bar width this column reserves beside its content, or zero.
    ///
    /// A column reserves the bar width exactly when it presents in Tabs mode. The
    /// bar takes nothing from the window, so no window constraint can change this
    /// answer.
    #[must_use]
    pub fn column_bar_width(&self, index: usize, viewport_height: Option<i32>) -> i32 {
        let bar_width = self.tabs_chrome.bar_width();
        if bar_width <= 0 {
            return 0;
        }
        if self.resolved_mode(index, viewport_height) == ColumnMode::Tabs {
            bar_width
        } else {
            0
        }
    }

    /// One column's horizontal geometry: content width plus the bar width it
    /// reserves.
    ///
    /// Fails when the column's width intent cannot be projected, which is the same
    /// condition that withholds its frame. The extent itself may be
    /// unrepresentable, which [`ColumnExtent::extent`] reports separately, because
    /// a caller that only reads the content width does not care.
    pub fn column_extent(
        &self,
        index: usize,
        viewport_height: Option<i32>,
    ) -> std::result::Result<ColumnExtent, WidthProjectionBlocked> {
        let content_width = self.effective_column_width(index)?.slot;
        Ok(ColumnExtent::new(
            content_width,
            self.column_bar_width(index, viewport_height),
            self.tabs_chrome.side(),
        ))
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
            .columns
            .get(index)
            .map(Column::state)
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

    /// Marks exactly one structural revision advance. Every structural edit
    /// calls this once, and nothing else needs to follow it: item height state
    /// moved with its item, so there is no second structure to repair.
    fn structure_changed(&mut self) {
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
            .position(|column| column.position_of(entity).is_some())
            .ok_or(Error::NotFound(format!(
                "{}: can not find window {entity} in the current pane.",
                function_name!()
            )))
    }

    /// Returns `true` if the strip contains the given entity.
    pub fn contains(&self, entity: Entity) -> bool {
        self.columns
            .iter()
            .any(|column| column.position_of(entity).is_some())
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
        self.columns
            .insert(index.min(self.len()), Column::single(entity));
        self.structure_changed();
    }

    /// Inserts a window as a brand-new single-panel column directly after the
    /// column that holds `anchor`, and reports the column the window landed in.
    ///
    /// The anchor names a **column**, not a position inside one: an anchor that
    /// is one member of a Stack or of a Native Tab group anchors the whole
    /// column, so the new column lands after every member of that column and the
    /// anchored column keeps its members, its selection and its weights.
    ///
    /// Returns `None` when `anchor` is not in this strip, which leaves the
    /// decision to the caller — [`enter_layout`] treats it as "no anchor" and
    /// appends. A window already in the strip is not inserted twice: it reports
    /// the column it is already in, exactly as [`Self::append`] changes nothing.
    pub fn insert_after(&mut self, anchor: Entity, entity: Entity) -> Option<ColumnId> {
        let index = self.index_of(anchor).ok()?;
        if let Some(existing) = self.column_id(entity) {
            return Some(existing);
        }
        self.insert_at(index + 1, entity);
        self.column_id(entity)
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
        self.columns.push_back(Column::single(entity));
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
        let anchor = if source < anchor { anchor - 1 } else { anchor };
        let destination = match placement {
            Placement::Before => anchor,
            Placement::After => anchor + 1,
        };
        self.columns.insert(destination.min(self.len()), column);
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

    /// Appends an already grouped column, keeping that column's identity and
    /// intent: the state travels inside the column value, so no caller has to
    /// remember to pass a matching one.
    pub(crate) fn append_column(&mut self, column: Column) {
        for entity in column.window_iter().collect::<Vec<_>>() {
            self.remove(entity);
        }
        self.columns.push_back(column);
        self.structure_changed();
    }

    pub(crate) fn append_strip(&mut self, other: &mut Self) {
        if other.columns.is_empty() {
            return;
        }
        self.columns.append(&mut other.columns);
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
            ..self.clone()
        };
        let split_item_ids = self
            .columns
            .iter()
            .flat_map(Column::items)
            .filter(|item| {
                item.members()
                    .iter()
                    .any(|member| selected.contains(member))
                    && item
                        .members()
                        .iter()
                        .any(|member| !selected.contains(member))
            })
            .map(WindowItem::id)
            .collect::<std::collections::HashSet<_>>();
        let split_ids = self
            .columns
            .iter()
            .filter(|column| {
                let members = column.window_iter().collect::<Vec<_>>();
                members.iter().any(|e| selected.contains(e))
                    && members.iter().any(|e| !selected.contains(e))
            })
            .map(|column| column.state.id)
            .collect::<std::collections::HashSet<_>>();
        for entity in extracted.all_windows() {
            if !selected.contains(&entity) {
                extracted.remove(entity);
            }
        }
        for entity in selected {
            self.remove(*entity);
        }
        for column in self.columns.iter_mut().chain(extracted.columns.iter_mut()) {
            if split_ids.contains(&column.state.id) {
                column.state = column.state.split();
            }
        }
        // A divided item must not keep its old identity on both sides of the
        // move: each surviving half is its own logical item now. The authored
        // weight is already on the item, so each half keeps it without being
        // re-derived from membership.
        for strip in [&mut *self, &mut extracted] {
            for column in &mut strip.columns {
                for item in column.items_mut() {
                    if split_item_ids.contains(&item.id()) {
                        item.fresh_identity();
                    }
                }
            }
            strip.structure_changed();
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

    /// Inserts `entities` as one logical item in a column at `index` (clamped to
    /// the column count), after removing any existing occurrences. One entity is
    /// a single-window item; several are one App-owned native tab group item.
    pub fn insert_tab_group_at(&mut self, index: usize, entities: &[Entity]) {
        let group = dedup_entities(entities);
        if group.is_empty() {
            return;
        }

        if self
            .columns
            .get(index)
            .is_some_and(|column| column.backs_exactly(&group))
        {
            return;
        }
        // The item that already backs the group keeps its identity *and* its
        // authored height state; the regroup only rewrites its membership.
        let Some(mut item) = group
            .iter()
            .find_map(|entity| self.item_backing(*entity).cloned())
            .or_else(|| WindowItem::group(&group))
        else {
            return;
        };
        let preserved = group.iter().find_map(|entity| {
            self.index_of(*entity)
                .ok()
                .and_then(|index| self.columns.get(index))
                .map(|column| column.state.clone())
        });
        for entity in &group {
            self.remove(*entity);
        }
        item.rebind(&group);
        // A leftover half of the same item may still hold this identity
        // elsewhere in the strip: the new item is its own logical item now, and
        // keeps the height state it already carries.
        if self.item_with_id(item.id()).is_some() {
            item.fresh_identity();
        }
        let state = match preserved {
            Some(state)
                if self
                    .columns
                    .iter()
                    .any(|column| column.state.id == state.id) =>
            {
                state.split()
            }
            Some(state) => state,
            None => ColumnState::default(),
        };
        let Some(column) = Column::with_state(state, vec![item]) else {
            return;
        };
        let index = index.min(self.len());
        self.columns.insert(index, column);
        self.structure_changed();
    }

    /// Adds `follower` to the logical item backing `leader`, making it a native
    /// tab group when it held only `leader`. The item keeps its identity.
    #[cfg(test)]
    pub fn convert_to_tab_group(&mut self, leader: Entity, follower: Entity) -> Result<()> {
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
        let members = {
            let item = self.columns[index]
                .item_containing(leader)
                .ok_or_else(|| Error::NotFound("window item no longer exists".into()))?;
            let mut members = vec![follower];
            members.extend(item.members().iter().copied());
            members
        };
        if let Some(item) = self.columns[index].item_containing_mut(leader) {
            item.rebind(&members);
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
        let Ok(index) = self.index_of(entity) else {
            return;
        };
        let emptied = self
            .columns
            .get_mut(index)
            .is_some_and(|column| column.remove_member(entity));
        if emptied {
            self.columns.remove(index);
        }
        self.structure_changed();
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
        if left == right || left >= self.len() || right >= self.len() {
            return;
        }
        self.columns.swap(left, right);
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
    #[cfg(test)]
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
    #[cfg(test)]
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

    #[cfg(test)]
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

        let Some(source) = self.columns.remove(index) else {
            return Ok(false);
        };
        let Some(target) = self.columns.get_mut(index - 1) else {
            // Unreachable: `index > 0` and only one column left the strip.
            self.columns.insert(index, source);
            return Ok(false);
        };
        // Each item keeps its own authored weight and native constraint, so
        // stacking is just a move of item lists into the target column.
        target.append_items(source.take_items());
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
        let Some(item) = self.columns[source].item_containing(entity).cloned() else {
            return Ok(false);
        };

        for member in item.window_iter() {
            self.remove(member);
        }
        // The target is in another column and cannot have been removed above.
        let target = self.index_of(onto)?;
        self.columns[target].push_item(item);
        self.structure_changed();
        Ok(true)
    }

    /// Exchanges named stack items without splitting native tab groups.
    #[cfg(feature = "lua")]
    pub(crate) fn swap_items(&mut self, first: Entity, second: Entity) -> Result<bool> {
        let left = self.index_of(first)?;
        let right = self.index_of(second)?;
        let (Some(first_item), Some(second_item)) = (
            self.columns[left].item_containing(first).cloned(),
            self.columns[right].item_containing(second).cloned(),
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
            self.columns[left].swap_items(first_slot, second_slot);
        } else {
            self.columns[left].items_mut()[first_slot] = second_item;
            self.columns[right].items_mut()[second_slot] = first_item;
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
        let Some(item_index) = self.columns[index].position_of(entity) else {
            return Err(Error::NotFound(format!("Entity {entity} not in stack")));
        };
        // A one-item column has nothing to split out, and `split_item` reports
        // that rather than leaving a half behind.
        let Some(unstacked) = self.columns[index].split_item(item_index) else {
            return Ok(false);
        };
        self.columns.insert(index + 1, unstacked);
        self.structure_changed();
        Ok(true)
    }

    /// Returns a vector of all window IDs present in all panels within the pane, maintaining their order.
    /// For stacked panels, all windows in the stack are included.
    ///
    /// # Returns
    ///
    /// A `Vec<Entity>` containing all window IDs.
    pub fn all_windows(&self) -> Vec<Entity> {
        self.columns.iter().flat_map(Column::window_iter).collect()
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
        let (anchors, _) = self.column_layout_anchors(
            get_window_frame,
            get_observed_frame,
            Some(layout_strip_height),
        );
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
                    Origin::new(anchor.content_left, next_y),
                    Size::new(anchor.content_width, height.slot),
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
        // The withheld question is about width resolution, not chrome, so no
        // viewport is needed: a column either has a trusted width anchor or it
        // does not.
        let (_, withheld_from) =
            self.column_layout_anchors(get_window_frame, get_observed_frame, None);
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
        viewport_height: Option<i32>,
    ) -> impl Iterator<Item = ColumnPlacement<'_>>
    where
        W: Fn(Entity) -> Option<IRect>,
    {
        self.column_positions_with_observed(get_window_frame, get_window_frame, viewport_height)
    }

    pub fn column_positions_with_observed<W, O>(
        &self,
        get_window_frame: &W,
        get_observed_frame: &O,
        viewport_height: Option<i32>,
    ) -> impl Iterator<Item = ColumnPlacement<'_>>
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        self.column_layout_anchors(get_window_frame, get_observed_frame, viewport_height)
            .0
            .into_iter()
            .map(ColumnLayoutAnchor::placement)
    }

    /// The columns whose placement the render has actually published, as slot
    /// origin and slot width.
    ///
    /// [`Self::column_positions_with_observed`] answers a **bounding** question:
    /// a column whose width intent is unresolved still contributes its observed
    /// width, so the columns after it keep a real x coordinate and a scroll range
    /// stays close to the truth. It may not answer a **target** question. While a
    /// width is unresolved the render publishes no frame for that column (see
    /// [`Self::relative_positions_with_observed`]) and every later column's x
    /// rests on the observed-width fallback, so a target computed from it points
    /// at a position that a ready width then moves: one animation, two targets.
    ///
    /// This projection therefore stops at the first column the render withholds.
    /// A caller that needs a column past that point gets no slot for it and must
    /// leave the strip where it is; the next structural change, after the width
    /// lands, re-derives the one final target.
    pub(crate) fn published_column_positions<W, O>(
        &self,
        get_window_frame: &W,
        get_observed_frame: &O,
        viewport_height: Option<i32>,
    ) -> impl Iterator<Item = ColumnPlacement<'_>>
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        self.column_layout_anchors(get_window_frame, get_observed_frame, viewport_height)
            .0
            .into_iter()
            .take_while(|anchor| anchor.width_ready)
            .map(ColumnLayoutAnchor::placement)
    }

    /// One column's placement anchor. `width_ready` distinguishes a projected
    /// slot width from a stable observed-width fallback used only to keep later
    /// columns aligned while this column's intent is unresolved.
    fn column_layout_anchors<'a, W, O>(
        &'a self,
        get_window_frame: &W,
        get_observed_frame: &O,
        viewport_height: Option<i32>,
    ) -> (Vec<ColumnLayoutAnchor<'a>>, Option<usize>)
    where
        W: Fn(Entity) -> Option<IRect>,
        O: Fn(Entity) -> Option<IRect>,
    {
        let mut positions = Vec::with_capacity(self.columns.len());
        let mut left = 0_i32;
        let mut withheld_from = None;
        for (index, column) in self.columns.iter().enumerate() {
            let mut observed_width = None;
            let mut participating = false;
            for entity in column.window_iter() {
                let Some(frame) = get_window_frame(entity) else {
                    continue;
                };
                if checked_frame_size(frame).is_none() {
                    continue;
                }
                participating = true;
                // `checked_frame_size` returns the frame's *size*, so this is the
                // observed width. It is never the frame's origin: an origin is a
                // position in global coordinates and using it as a width would
                // put every following column on a made-up edge.
                if let Some(observed_size) = get_observed_frame(entity).and_then(checked_frame_size)
                {
                    observed_width.get_or_insert(observed_size.x);
                }
            }
            if !participating {
                continue;
            }

            let (content_width, width_ready) = if let Ok(width) = self.effective_column_width(index)
            {
                (width.slot, true)
            } else {
                let Some(width) = observed_width else {
                    // An unavailable anchor is unknown. Do not invent one from
                    // authored or presented geometry, and do not slide later
                    // columns back to a made-up edge. Every column after this
                    // one depends on its x extent, so end this projection.
                    withheld_from = Some(index);
                    break;
                };
                (width, false)
            };
            // The column occupies its content width plus the bar width it
            // reserves; later columns start after the extent, never after the
            // content width alone.
            let extent_rule = ColumnExtent::new(
                content_width,
                self.column_bar_width(index, viewport_height),
                self.tabs_chrome.side(),
            );
            let (Some(extent), Some(content_offset)) =
                (extent_rule.extent(), extent_rule.content_offset())
            else {
                return (Vec::new(), Some(0));
            };
            let Some(content_left) = left.checked_add(content_offset) else {
                return (Vec::new(), Some(0));
            };
            let Some(right) = left.checked_add(extent) else {
                return (Vec::new(), Some(0));
            };
            positions.push(ColumnLayoutAnchor {
                index,
                column,
                slot_left: left,
                content_left,
                content_width,
                extent,
                bar_width: extent_rule.bar_width(),
                side: self.tabs_chrome.side(),
                width_ready,
            });
            left = right;
        }
        (positions, withheld_from)
    }

    pub fn tabbed(&self, entity: Entity) -> bool {
        self.item_backing(entity)
            .is_some_and(WindowItem::is_tab_group)
    }

    pub fn tab_group(&self, entity: Entity) -> Option<Vec<Entity>> {
        self.tab_group_members(entity).map(<[Entity]>::to_vec)
    }

    /// Native tabs retain individual identities but only the selected member
    /// represents the physical window for ordinary geometry writes.
    pub(crate) fn is_inactive_tab(&self, entity: Entity, focused: Option<Entity>) -> bool {
        self.tab_group_members(entity)
            .is_some_and(|tabs| representative_member(tabs, focused) != Some(entity))
    }

    /// The window the logical item backing `entity` currently presents. Item
    /// facts (icons, titles, caps) come from this surface only, never from a
    /// dormant native tab.
    pub(crate) fn item_representative(
        &self,
        entity: Entity,
        focused: Option<Entity>,
    ) -> Option<Entity> {
        self.item_backing(entity)
            .and_then(|item| item.representative(focused))
    }

    /// The logical item backing `entity`, selected or dormant.
    fn item_backing(&self, entity: Entity) -> Option<&WindowItem> {
        self.columns
            .iter()
            .find_map(|column| column.item_containing(entity))
    }

    /// The item carrying `id` anywhere in the strip. Identity uniqueness is
    /// maintained by the structural edits themselves, so this is a lookup, not a
    /// re-association pass.
    fn item_with_id(&self, id: StackItemId) -> Option<&WindowItem> {
        self.columns
            .iter()
            .flat_map(Column::items)
            .find(|item| item.id() == id)
    }

    fn tab_group_members(&self, entity: Entity) -> Option<&[Entity]> {
        self.item_backing(entity)
            .filter(|item| item.is_tab_group())
            .map(WindowItem::members)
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

    fn render_app() -> App {
        let mut app = App::new();
        app.insert_resource(Config::default());
        app.init_resource::<TabsSelectionState>();
        app.add_systems(Update, (sync_tabs_chrome, position_layout_windows).chain());
        app
    }

    #[cfg(feature = "lua")]
    fn render_config_app(config: Config) -> App {
        let mut app = App::new();
        app.insert_resource(config);
        app.init_resource::<TabsSelectionState>();
        app.init_resource::<DesiredFrameWrites>();
        app.add_systems(
            Update,
            (
                sync_tabs_chrome,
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

    /// Republishes the configuration with a new column default mode.
    ///
    /// This is the same path a Lua hot reload takes: the configuration resource
    /// is swapped and marked changed, and Render decides what that means.
    fn set_default_mode(app: &mut App, mode: crate::column_tabs::ColumnDefaultMode) {
        let column_tabs = app.world().resource::<Config>().column_tabs();
        let replacement = Config::from_options_and_column_tabs(
            crate::config::MainOptions {
                column_default_mode: Some(mode),
                ..Default::default()
            },
            column_tabs,
        );
        let mut config = app.world_mut().resource_mut::<Config>();
        config.replace_inner_from(&replacement);
        config.set_changed();
    }

    #[test]
    fn a_narrow_column_centers_without_rewriting_authored_intent() {
        let mut app = render_app();
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let window = spawn_window(world, NARROW_WIDTH);
        let strip = spawn_strip(world, display, window, true);
        let before = {
            let strip = app
                .world()
                .get::<LayoutStrip>(strip)
                .expect("fixture strip");
            (
                strip.column_state(0).expect("fixture column").width,
                app.world()
                    .get::<LayoutPosition>(window)
                    .expect("fixture layout position")
                    .0,
            )
        };

        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT),
            "a 600pt window centers inside its 900pt column"
        );
        let after = {
            let strip = app
                .world()
                .get::<LayoutStrip>(strip)
                .expect("fixture strip");
            (
                strip.column_state(0).expect("fixture column").width,
                app.world()
                    .get::<LayoutPosition>(window)
                    .expect("fixture layout position")
                    .0,
            )
        };
        assert_eq!(
            after, before,
            "centering is presentation only: it rewrites neither the width intent nor the layout position"
        );
    }

    #[test]
    #[cfg(feature = "lua")]
    fn config_hot_reload_drives_column_default_mode_relayout_without_same_mode_churn() {
        let mut app = render_config_app(
            Config::try_from(
                r#"{"options": {"column_default_mode": "stack"}, "column_tabs": {"bar_position": "right"}}"#,
            )
            .expect("stack config should parse"),
        );
        let world = app.world_mut();
        let display = spawn_display(world, true);
        let window = spawn_window(world, NARROW_WIDTH);
        spawn_strip(world, display, window, true);

        app.update();
        assert_eq!(
            desired_frame(app.world_mut(), window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT),
            "a Stack column keeps the item's own height"
        );

        for (configured, expected) in [
            // A Tabs column fills the whole viewport: the bar is beside it.
            ("tabs", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
            ("stack", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
            // Auto derives Stack from content that exactly fits the viewport.
            ("auto", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
            ("tabs", IRect::new(150, 0, 750, VIEWPORT_HEIGHT)),
        ] {
            let replacement = Config::try_from(
                format!(
                    r#"{{"options": {{"column_default_mode": "{configured}"}}, "column_tabs": {{"bar_position": "right"}}}}"#
                )
                .as_str(),
            )
            .expect("replacement config should parse");
            let mut config = app.world_mut().resource_mut::<Config>();
            config.replace_inner_from(&replacement);
            config.set_changed();
            app.update();
            assert_eq!(
                desired_frame(app.world_mut(), window),
                expected,
                "default mode {configured} should drive the existing relayout path"
            );
        }

        let writes_before_same_default = app.world().resource::<DesiredFrameWrites>().0;
        let replacement = Config::try_from(
            r#"{"options": {"column_default_mode": "tabs"}, "column_tabs": {"bar_position": "right"}}"#,
        )
        .expect("same-mode config should parse");
        let mut config = app.world_mut().resource_mut::<Config>();
        config.replace_inner_from(&replacement);
        config.set_changed();
        app.update();
        assert_eq!(
            app.world().resource::<DesiredFrameWrites>().0,
            writes_before_same_default,
            "a reload that changes nothing must not trigger another frame write"
        );
    }

    #[test]
    #[cfg(feature = "lua")]
    fn a_config_change_does_not_render_an_inactive_display() {
        let mut app = render_config_app(
            Config::try_from(
                r#"{"options": {"column_default_mode": "stack"}, "column_tabs": {"bar_position": "right"}}"#,
            )
            .expect("stack config should parse"),
        );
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
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT)
        );
        // The seeding update is a render of its own; clear its effect so the
        // assertion below is about the configuration change only.
        app.world_mut()
            .entity_mut(inactive_window)
            .remove::<WindowFrameMotion>();

        set_default_mode(&mut app, crate::column_tabs::ColumnDefaultMode::Tabs);
        app.update();

        assert_eq!(
            desired_frame(app.world_mut(), active_window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT),
            "the explicit right-bar fixture keeps the content origin and height"
        );
        assert_eq!(
            desired_frame(app.world_mut(), inactive_window),
            IRect::new(150, 0, 750, VIEWPORT_HEIGHT),
            "the inactive display keeps the frames its own default mode gave it"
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
    fn a_column_tabs_bar_reload_reprojects_the_column_extent_in_the_same_frame() {
        // The default table (left, 28pt) is the baseline.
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
                IRect::new(28, 0, COLUMN_WIDTH + 28, VIEWPORT_HEIGHT),
                "the default left bar shifts content without changing its size or height"
            );
        }
        assert_eq!(
            app.world()
                .get::<LayoutStrip>(strip)
                .expect("strip")
                .column_extent(0, Some(VIEWPORT_HEIGHT))
                .expect("the column width resolves")
                .extent(),
            Some(COLUMN_WIDTH + 28),
            "the default left bar reserves 28pt beside the content"
        );

        // A hot reload that moves the bar to the right with a new width must land
        // the new extent and frame in the same frame the new configuration
        // appears in, so no bar can be drawn against geometry it does not describe.
        let reloaded = Config::try_from(
            r#"{"column_tabs": {"bar_position": "right", "bar_width": 40, "icon_size": 18}}"#,
        )
        .expect("hot-reload configuration");
        app.world()
            .resource::<Config>()
            .replace_inner_from(&reloaded);
        app.world_mut().resource_mut::<Config>().set_changed();
        app.update();
        let strip_row = app.world().get::<LayoutStrip>(strip).expect("strip");
        assert_eq!(
            strip_row.tabs_chrome().side(),
            crate::config::column_tabs::TabsBarPosition::Right,
            "the reload publishes the new side"
        );
        assert_eq!(
            strip_row
                .column_extent(0, Some(VIEWPORT_HEIGHT))
                .expect("width resolves")
                .extent(),
            Some(COLUMN_WIDTH + 40),
            "the reload publishes the new reserved width"
        );
        for window in windows {
            let frame = desired_frame(app.world_mut(), window);
            assert_eq!(
                frame.width(),
                COLUMN_WIDTH,
                "the reloaded bar never changes the window content width"
            );
            assert_eq!(
                frame.height(),
                VIEWPORT_HEIGHT,
                "the reloaded bar never changes the window content height"
            );
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one end-to-end schedule test proves both transition directions and state retention"
    )]
    fn stack_and_tabs_relayout_on_default_mode_and_constraint_changes_without_losing_intent() {
        let mut app = render_app();
        app.world_mut().insert_resource(
            Config::try_from(r#"{"column_tabs": {"bar_position": "right"}}"#)
                .expect("explicit right-bar fixture"),
        );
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

        // Content that overflows the viewport stays Stack under a forced Stack
        // default, which is exactly the vertical-scroll case.
        set_default_mode(&mut app, crate::column_tabs::ColumnDefaultMode::Stack);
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

        set_default_mode(&mut app, crate::column_tabs::ColumnDefaultMode::Tabs);
        app.update();

        for window in windows {
            assert_eq!(
                desired_frame(app.world_mut(), window),
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT),
                "a Tabs item fills the whole viewport; the bar takes no height"
            );
        }

        // Auto decides the constraint phase: content that exactly equals the
        // viewport stays Stack, so these frames describe the same vertical stack.
        set_default_mode(&mut app, crate::column_tabs::ColumnDefaultMode::Auto);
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
            IRect::new(0, 0, COLUMN_WIDTH, 260),
            "content that exactly fits stays Stack, so the frames stay a vertical stack"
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
                IRect::new(0, 0, COLUMN_WIDTH, VIEWPORT_HEIGHT)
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

    /// A stack of `count` windows in one column, with a viewport, ready for
    /// ticket questions: width and height projection both resolve. The `World`
    /// comes back so a test can spawn an entity the strip does not hold.
    fn stacked_columns(count: usize) -> (World, LayoutStrip, Vec<Entity>) {
        let mut world = World::new();
        let entities = (0..count)
            .map(|_| world.spawn_empty().id())
            .collect::<Vec<_>>();
        let mut strip = LayoutStrip::new(7);
        for entity in &entities {
            strip.append(*entity);
        }
        for entity in entities.iter().skip(1) {
            strip.stack(*entity).expect("stack the neighbours");
        }
        strip.set_width_context(Some(DISPLAY_WIDTH), WidthIntent::Absolute(600.0));
        strip.set_height_context(Some(VIEWPORT_HEIGHT));
        (world, strip, entities)
    }

    /// `intent_ticket` reads every fact a frame round may compare, and reads it
    /// from the one place that owns it: the strip, its column, and the item.
    #[test]
    fn an_intent_ticket_carries_the_facts_the_strip_owns() {
        let (mut world, strip, entities) = stacked_columns(2);
        let outside = world.spawn_empty().id();
        let entity = entities[1];
        let index = strip.index_of(entity).expect("stacked member");
        let column = strip.column_state(index).expect("column state").id;
        let item = strip.height_state(entity).expect("stack item");
        let width = strip
            .effective_column_width(index)
            .expect("resolvable width")
            .slot;

        let ticket = strip.intent_ticket(entity).expect("ticket");
        assert_eq!(ticket.column, column);
        assert_eq!(ticket.structure, strip.structure_revision());
        assert_eq!(
            ticket.width,
            strip
                .column_state(index)
                .expect("column state")
                .intent_revision
        );
        assert_eq!(
            ticket.height,
            strip
                .column_state(index)
                .expect("column state")
                .height_revision
        );
        assert_eq!(ticket.item, item.id());
        assert_eq!(ticket.item_height, item.height_intent_revision());
        assert_eq!(ticket.width_slot, Some(width));
        assert_eq!(
            ticket.height_slot, None,
            "the identity ticket performs no height projection"
        );

        let projected = strip
            .projected_intent_ticket(entity, &|_| true)
            .expect("projected ticket");
        assert!(
            projected.height_slot.is_some(),
            "the projected ticket answers where the item lands"
        );
        assert_eq!(
            projected.column, ticket.column,
            "the projected ticket is the same edit, not a second reading of it"
        );
        assert_eq!(projected.width, ticket.width);
        assert_eq!(projected.height, ticket.height);
        assert_eq!(projected.item_height, ticket.item_height);
        assert_eq!(projected.width_slot, ticket.width_slot);

        assert!(
            strip.intent_ticket(outside).is_none(),
            "an entity outside the strip has no edit to bind"
        );
    }

    /// Each revision the ticket carries is read by exactly one question. This is
    /// the property the old `(ColumnId, u64, u64, u64, u64, i32)` tuple could not
    /// state: there, `height` and `item_height` were adjacent `u64`s and a swap
    /// would have been compiled without a word.
    #[test]
    fn each_revision_answers_its_own_question() {
        let column = ColumnId(1);
        let item = StackItemId(1);
        // structure 1, width revision 2, column height revision 3, item height
        // revision 4, resolved width slot 500.
        let base = IntentTicket::test_identity(column, 1, 2, 3, item, 4, Some(500));

        let structural = IntentTicket::test_identity(column, 2, 2, 3, item, 4, Some(500));
        assert!(
            structural.newer_than(&base),
            "a structural edit is a new edit"
        );
        assert!(!structural.resolves_a_newer_width_than(&base));
        assert!(!structural.edits_a_newer_item_height_than(&base));

        // A column height edit belongs to the column, not to this item.
        let column_height = IntentTicket::test_identity(column, 1, 2, 4, item, 4, Some(500));
        assert!(column_height.newer_than(&base));
        assert!(
            !column_height.edits_a_newer_item_height_than(&base),
            "the item height question must not read the column height revision"
        );

        // The item's own height revision is what that question reads.
        let own_height = IntentTicket::test_identity(column, 1, 2, 3, item, 5, Some(500));
        assert!(own_height.edits_a_newer_item_height_than(&base));

        // The width question reads the resolved slot, not the width revision.
        let resolved = IntentTicket::test_identity(column, 1, 3, 3, item, 4, Some(512));
        assert!(resolved.resolves_a_newer_width_than(&base));
        let same_slot = IntentTicket::test_identity(column, 1, 3, 3, item, 4, Some(500));
        assert!(
            !same_slot.resolves_a_newer_width_than(&base),
            "an unchanged resolved slot is not a new width edit"
        );

        // Each column owns its own revision counters, so no cross-column answer.
        let other_column = IntentTicket::test_identity(ColumnId(2), 1, 2, 3, item, 4, Some(500));
        assert!(!other_column.newer_than(&base));
        assert!(!other_column.resolves_a_newer_width_than(&base));
        assert!(!other_column.edits_a_newer_item_height_than(&base));
        assert!(!base.newer_than(&base), "a ticket is not newer than itself");
    }

    /// A column height edit that moves no weight moves the column's revision for
    /// every member, and must leave every window's own height edit untouched: a
    /// neighbour must not be aligned as if the edit were its own (ADR 0011).
    #[test]
    fn a_column_height_edit_is_not_a_new_item_height_edit_for_a_neighbour() {
        let (_world, mut strip, entities) = stacked_columns(3);
        let before = entities
            .iter()
            .map(|entity| strip.intent_ticket(*entity).expect("ticket"))
            .collect::<Vec<_>>();
        strip
            .set_height_weight(entities[1], 2.0)
            .expect("re-author the middle item's weight");
        let after = entities
            .iter()
            .map(|entity| strip.intent_ticket(*entity).expect("ticket"))
            .collect::<Vec<_>>();

        for (position, (old, new)) in before.iter().zip(&after).enumerate() {
            assert_ne!(
                old.height, new.height,
                "the column height revision moves for every member ({position})"
            );
            assert_eq!(
                new.edits_a_newer_item_height_than(old),
                position == 1,
                "only the item whose weight changed carries a new height edit ({position})"
            );
            assert!(
                !new.resolves_a_newer_width_than(old),
                "a height edit never looks like a width edit ({position})"
            );
        }
    }

    /// A native height constraint is a column-level observation. It moves the
    /// column's height revision and no item's, so nothing looks re-authored.
    #[test]
    fn a_native_height_constraint_moves_no_item_height_edit() {
        let (_world, mut strip, entities) = stacked_columns(3);
        let before = entities
            .iter()
            .map(|entity| strip.intent_ticket(*entity).expect("ticket"))
            .collect::<Vec<_>>();
        let item = strip.height_state(entities[1]).expect("stack item").id();
        assert!(
            strip
                .set_native_height_constraint(item, Some(HeightConstraint { min: 200, max: 900 }))
                .expect("set the native constraint")
        );
        for (position, entity) in entities.iter().enumerate() {
            let new = strip.intent_ticket(*entity).expect("ticket");
            assert_ne!(
                before[position].height, new.height,
                "the column height revision moves ({position})"
            );
            assert!(
                !new.edits_a_newer_item_height_than(&before[position]),
                "a native constraint is not an authored item edit ({position})"
            );
        }
    }
}

/// Where [`enter_layout`] puts the arriving window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryPlacement {
    /// Directly after the whole column that holds this window, as a new column.
    AfterColumn(Entity),
    /// The last column: the place for a window with no anchor to sit behind.
    LastColumn,
}

/// Puts a window into its Space's strip — the one place that decides where a
/// window enters the layout.
///
/// A window arriving for the first time and a window coming back take their
/// place through the same two calls: [`EntryPlacement::AfterColumn`] inserts a
/// new column directly after the whole column holding the anchor window, and
/// [`EntryPlacement::LastColumn`] appends, which is also what an anchor that no
/// longer resolves degrades to.
///
/// The caller names the anchor; nothing here reads the focus coordinator, the
/// configured insert index, the slot the window left, or where the window
/// currently sits. Placement is therefore a structural decision taken by the one
/// caller that knows which window held focus when this window arrived, and the
/// strip stays a pure structure. An inserted column is a fresh column with fresh
/// identity and default intent — an anchor never makes the new window a member of
/// its column. Returns the id of the column the window landed in.
pub(crate) fn enter_layout(
    strip: &mut LayoutStrip,
    entity: Entity,
    placement: EntryPlacement,
) -> Option<ColumnId> {
    membership::apply(strip, membership::enter(entity, placement)).column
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
    column
        .window_iter()
        .any(|entity| changed_entities.contains(&entity))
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
        .filter_map(|(_, layout_strip, child_of, _, _, _)| {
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
///
/// The frame a Space becomes active is not one of those frames. The structural
/// change it carries is the handover itself (windows returning to the strip, a
/// retained column releasing a hold), and neither input this pass reads has
/// settled yet: the focus it projects is still the Space that was left, and the
/// column widths it measures may still be unresolved. A target derived from them
/// is provisional — the arrival publishes the real layout and the confirmed focus
/// a moment later, so the strip would animate twice for one intent. The reveal
/// for that arrival belongs to the focus path, which runs after the confirmation
/// in `PostUpdate` and writes one final target. This is the same rule
/// `reshuffle_layout_strip` and `ensure_visible_in_strip` already apply.
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn scroll_strip_after_layout_change(
    changed_strips: ChangedLayoutStrips,
    displays: DisplayViewports,
    placement: super::params::LayoutPlacement,
    placement_pending: WindowPlacementPending,
    config: Res<Config>,
    mut commands: Commands,
) {
    let focused = placement.windows.focused().map(|(_, entity)| entity);
    let mode = config.position_mode();
    for (strip_entity, strip, child_of, strip_offset, column_scrolling, active_marker) in
        changed_strips
    {
        if crate::ecs::scroll::strip_activation(active_marker.as_ref())
            == crate::ecs::scroll::StripActivation::Arrival
        {
            trace!(
                "scroll_strip_after_layout_change: skipping newly active workspace {strip_entity}"
            );
            continue;
        }
        let Some(viewport) =
            crate::ecs::scroll::strip_viewport(child_of.parent(), &displays, &config)
        else {
            continue;
        };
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
        crate::ecs::scroll::apply_reveal(
            crate::ecs::scroll::RevealRequest {
                target: crate::ecs::scroll::ScrollTarget {
                    entity: strip_entity,
                    strip,
                    mode,
                    viewport,
                    current: strip_offset.0,
                },
                entity,
                reason: crate::ecs::scroll::RevealReason::StructuralChange,
                mode: crate::ecs::scroll::RevealMode::Position(mode),
                target_y: strip_offset.0.y,
            },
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
                &|candidate| placement.height_eligible(candidate),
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

        if crate::ecs::scroll::strip_activation(active_marker.as_ref())
            == crate::ecs::scroll::StripActivation::Arrival
        {
            trace!("reshuffle_layout_strip: skipping newly active workspace {strip_entity}");
            return;
        }
        let Some(display_bounds) =
            crate::ecs::scroll::strip_viewport(child.parent(), &displays, &config)
        else {
            return;
        };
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
        // this pass may not overrule it: it states the same reveal request the
        // focus path does, so one entry owns the target.
        let mode = config.position_mode();
        crate::ecs::scroll::apply_reveal(
            crate::ecs::scroll::RevealRequest {
                target: crate::ecs::scroll::ScrollTarget {
                    entity: strip_entity,
                    strip,
                    mode,
                    viewport: display_bounds,
                    current: strip_offset.0,
                },
                entity,
                reason: crate::ecs::scroll::RevealReason::StructuralChange,
                mode: crate::ecs::scroll::RevealMode::Position(mode),
                target_y: display_bounds.min.y,
            },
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
                &|candidate| placement.height_eligible(candidate),
                &mut commands,
            );
        }
    });
}

/// Makes an `EnsureVisibleMarker` window visible with the minimum shortfall.
///
/// A click ([ADR 0034](../../docs/adr/0034-click-intent-owns-reveal.md)), a
/// navigation request, and an edit that must keep its window on screen all ask
/// the same thing: "move only if this column is not fully on screen". That is
/// `RevealMode::Position(PositionMode::Visible)`, and it is derived by the one
/// reveal entry from the published column projection — not from the window's
/// transient `LayoutPosition`, which is why the parking-era position can no
/// longer become a scroll target. A column that is already fully visible moves
/// nothing.
///
/// The marker is the intent, and the intent belongs to the Space that owns the
/// window: a click that names a window in a Space the user is not looking at
/// keeps its marker until that Space is the active one, and the activation frame
/// itself writes nothing
/// ([ADR 0036](../../docs/adr/0036-active-visible-space-gates-reveal.md)).
#[instrument(level = Level::DEBUG, skip_all)]
pub(crate) fn ensure_visible_in_strip(
    markers: EnsureVisibleMarkers,
    strips: StripPlacements,
    displays: DisplayViewports,
    placement: super::params::LayoutPlacement,
    config: Res<Config>,
    mut commands: Commands,
) {
    for (entity,) in markers {
        let Some((strip, strip_entity, strip_offset, child, active_marker, _)) =
            strips.into_iter().find(|s| s.0.contains(entity))
        else {
            // A window in no strip has no column to reveal.
            if let Ok(mut cmd) = commands.get_entity(entity) {
                cmd.try_remove::<EnsureVisibleMarker>();
            }
            continue;
        };
        match crate::ecs::scroll::strip_activation(active_marker.as_ref()) {
            // The intent waits for its Space: writing now would scroll a surface
            // nobody can see, and the arrival would correct it a frame later.
            crate::ecs::scroll::StripActivation::Waiting => {
                trace!("ensure_visible_in_strip: waiting for its Space {strip_entity}");
                continue;
            }
            // The arrival's own reveal is the focus path's, which runs after the
            // confirmed focus in `PostUpdate`.
            crate::ecs::scroll::StripActivation::Arrival => {
                trace!("ensure_visible_in_strip: skipping newly active workspace {strip_entity}");
                continue;
            }
            crate::ecs::scroll::StripActivation::Settled => {}
        }
        // From here the intent is consumed, whether or not it moves anything.
        if let Ok(mut cmd) = commands.get_entity(entity) {
            cmd.try_remove::<EnsureVisibleMarker>();
        }
        let Some(viewport) = crate::ecs::scroll::strip_viewport(child.parent(), &displays, &config)
        else {
            continue;
        };
        let mode = config.position_mode();
        crate::ecs::scroll::apply_reveal(
            crate::ecs::scroll::RevealRequest {
                target: crate::ecs::scroll::ScrollTarget {
                    entity: strip_entity,
                    strip,
                    mode,
                    viewport,
                    current: strip_offset.0,
                },
                entity,
                reason: crate::ecs::scroll::RevealReason::EnsureVisible,
                mode: crate::ecs::scroll::RevealMode::Position(
                    crate::position::PositionMode::Visible,
                ),
                target_y: strip_offset.0.y,
            },
            &placement.windows,
            &placement.participants,
            &mut commands,
        );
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
                tiling_eligible: participation::tiling_eligible_of(tiling_ineligible),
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
    let tabs_projection_changed = tabs_selection.is_changed();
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

        let center_narrow_items = true;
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
    /// This stays in this module because it edits the column's private intent
    /// state directly. It is `#[cfg(test)]`, so no release build carries it.
    pub(crate) fn fixture_relative_positions<W>(
        &self,
        height: i32,
        frame: &W,
    ) -> std::vec::IntoIter<(Entity, IRect)>
    where
        W: Fn(Entity) -> Option<IRect>,
    {
        let mut strip = self.clone();
        for column in &mut strip.columns {
            let width = if let Some(size) = column
                .window_iter()
                .filter_map(frame)
                .find_map(checked_frame_size)
            {
                WidthIntent::Absolute(f64::from(size.x))
            } else {
                WidthIntent::Absolute(1.0)
            };
            column.state_mut().width = width;
        }
        strip
            .relative_positions(height, frame)
            .collect::<Vec<_>>()
            .into_iter()
    }
}
