//! Render: the pure derivation of a Space's target desktop layout.
//!
//! [`render_desktop_layout`] takes every input by value — the strip, the focused
//! entity, the retained strip offset, the position mode, the strip's swiping
//! flag, the display's usable viewport, a by-value snapshot of each member's
//! geometry, and the config — and returns a [`DesktopLayout`] mapping each member
//! to the rectangle it should have. It reads no `World` and writes none, so it is
//! the single producer of layout targets and can be tested without Bevy.
//!
//! The strip offset is retained state (ADR 0014), not something this stage
//! computes: `render = f(layout, focus, offset, mode)` receives the offset the
//! focus/structural/scroll writers have already resolved. `focus` and `mode` are
//! therefore carried as inputs for that model and recorded in the trace; the
//! offset already encodes their resolved decision.

use bevy::ecs::entity::{Entity, EntityHashMap, EntityHashSet};
use bevy::math::IRect;
use tracing::{Level, instrument, trace};

use crate::column_tabs::{
    ColumnDefaultMode, ColumnMode, TabsBarPlacement, TabsBarSuppressed, place_tabs_bar,
    resolve_column_mode,
};
use crate::config::Config;
use crate::config::column_tabs::TabsBarPosition;
use crate::ecs::NativeWindowSizeRange;
use crate::ecs::column_tabs_presentation::TabsSelectionState;
use crate::ecs::layout::{
    ColumnId, LayoutStrip, StackItemId, StripWindowContext, projected_window_frame,
};
use crate::ecs::tiled_visibility::ParkingSide;
use crate::ecs::window_frame::{checked_frame_size, checked_window_frame};
use crate::manager::{Origin, Size};
use crate::position::PositionMode;
use crate::presentation::{SlotPoint, SlotRect};

/// A member's native horizontal maximum, already converted to padded slot
/// coordinates. `Unknown` is a fail-safe: it never authorizes shrinking a
/// frame. `Unbounded` explicitly permits the full column width.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum HorizontalCap {
    #[default]
    Unknown,
    Unbounded,
    Bounded(i32),
}

/// A member's native vertical maximum, already converted to padded slot
/// coordinates. It uses the same fail-safe policy as [`HorizontalCap`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum VerticalCap {
    #[default]
    Unknown,
    Unbounded,
    Bounded(i32),
}

/// Converts one observed native range into a padded slot-space cap.
///
/// A malformed range or an unrepresentable padding sum stays `Unknown`; this
/// path never guesses a smaller frame from partial evidence.
pub(crate) fn padded_horizontal_cap(
    range: NativeWindowSizeRange,
    horizontal_padding: i32,
) -> HorizontalCap {
    let NativeWindowSizeRange::Known(range) = range else {
        return match range {
            NativeWindowSizeRange::KnownUnbounded => HorizontalCap::Unbounded,
            // A record that declares no constraints states no width bound, so
            // this path may not narrow the frame from it (ADR 0032).
            NativeWindowSizeRange::Unknown | NativeWindowSizeRange::Undeclared => {
                HorizontalCap::Unknown
            }
            NativeWindowSizeRange::Known(_) => unreachable!("Known is handled above"),
        };
    };
    if horizontal_padding < 0 || range.min.x <= 0 || range.max.x <= 0 || range.max.x < range.min.x {
        return HorizontalCap::Unknown;
    }
    if range.max.x == i32::MAX {
        return HorizontalCap::Unbounded;
    }
    let Some(padding) = horizontal_padding.checked_mul(2) else {
        return HorizontalCap::Unknown;
    };
    let Some(max) = range.max.x.checked_add(padding) else {
        return HorizontalCap::Unknown;
    };
    HorizontalCap::Bounded(max)
}

/// Converts one observed native range into a padded slot-space vertical cap.
/// Unknown or malformed evidence stays [`VerticalCap::Unknown`], which Tabs
/// treats as the safe full-viewport height.
pub(crate) fn padded_vertical_cap(
    range: NativeWindowSizeRange,
    vertical_padding: i32,
) -> VerticalCap {
    let NativeWindowSizeRange::Known(range) = range else {
        return match range {
            NativeWindowSizeRange::KnownUnbounded => VerticalCap::Unbounded,
            NativeWindowSizeRange::Unknown | NativeWindowSizeRange::Undeclared => {
                VerticalCap::Unknown
            }
            NativeWindowSizeRange::Known(_) => unreachable!("Known is handled above"),
        };
    };
    if vertical_padding < 0 || range.min.y <= 0 || range.max.y <= 0 || range.max.y < range.min.y {
        return VerticalCap::Unknown;
    }
    if range.max.y == i32::MAX {
        return VerticalCap::Unbounded;
    }
    let Some(padding) = vertical_padding.checked_mul(2) else {
        return VerticalCap::Unknown;
    };
    let Some(max) = range.max.y.checked_add(padding) else {
        return VerticalCap::Unknown;
    };
    if max <= 0 {
        VerticalCap::Unknown
    } else {
        VerticalCap::Bounded(max)
    }
}

/// Converts one observed native range into its padded slot-space vertical
/// minimum, or `None` when the evidence cannot state one.
///
/// This is only used to decide whether a Column Tabs bar leaves enough room for
/// every item. Unusable evidence answers `None`, which never suppresses a bar.
pub(crate) fn padded_vertical_min(
    range: NativeWindowSizeRange,
    vertical_padding: i32,
) -> Option<i32> {
    let NativeWindowSizeRange::Known(range) = range else {
        return None;
    };
    if vertical_padding < 0 || range.min.y <= 0 || range.max.y < range.min.y {
        return None;
    }
    range.min.y.checked_add(vertical_padding.checked_mul(2)?)
}

/// One strip member's geometry as Render sees it, by value.
///
/// The frame is the member's checked current frame (its `Bounds` supply the size
/// the column/stack solve reads); padding and parking come from the member's own
/// state, never from the `World`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RenderWindow {
    /// The member's current frame, already checked for a positive size.
    pub frame: IRect,
    /// The last native observation, used only to anchor later columns while
    /// this member's own width intent is unresolved.
    pub observed_frame: Option<IRect>,
    /// The horizontal padding this window's geometry is reported in.
    pub horizontal_padding: i32,
    /// The member's padded native maximum, used only by Enabled centering.
    pub horizontal_cap: HorizontalCap,
    /// The member's padded native maximum, used only by Enabled Tabs height.
    pub vertical_cap: VerticalCap,
    /// The member's padded native minimum height, absent when the native range is
    /// unknown or unusable. Only the Column Tabs bar fallback reads it: a bar
    /// that would leave less than this height is hidden rather than writing a
    /// frame macOS refuses.
    pub vertical_min: Option<i32>,
    /// Tiling eligibility has not demoted this member from its current item.
    pub tiling_eligible: bool,
    /// Parking when the member is a detached tile.
    pub parking: Option<ParkingSide>,
}

/// The active item and front representative Render selected for one Tabs
/// column. The next raise/focus slice consumes this metadata; Render itself
/// never raises or focuses a window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TabsColumnSelection {
    pub column: ColumnId,
    pub active_item: StackItemId,
    pub front_representative: Entity,
}

/// A Space's target desktop layout: each member's target rectangle, plus the
/// monotonic version of the snapshot it came from.
///
/// This is the currency between stages, not a module: [`render_desktop_layout`]
/// returns it and [`super::diff::diff_desktop_layout`] compares two of them.
///
/// The swiping flag and vertical-move threshold ride along because the Diff
/// stage owns the snap decision and must stay a two-input function; they are not
/// part of the window map.
/// One Column Tabs column's bar and the window viewport it leaves, in global
/// slot coordinates.
///
/// This is geometry evidence, not the overlay itself: the `AppKit` bar is built
/// from the same [`place_tabs_bar`] inputs in `ecs::tabs_bar`, so a bar can never
/// disagree with the frames its column was given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TabsBarRecord {
    /// The column the bar belongs to.
    pub column: ColumnId,
    /// The bar rectangle, absent when the bar is suppressed for this column.
    pub bar: Option<IRect>,
    /// The window viewport this column's items were projected against.
    pub content: IRect,
    /// Why the bar is hidden, when it is.
    pub suppressed: Option<TabsBarSuppressed<StackItemId>>,
    /// Which side of the column the bar occupies.
    pub position: TabsBarPosition,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DesktopLayout {
    frames: EntityHashMap<IRect>,
    tabs_columns: Vec<TabsColumnSelection>,
    tabs_bars: Vec<TabsBarRecord>,
    version: u64,
    swiping: bool,
    vertical_move_threshold: i32,
}

impl DesktopLayout {
    /// An empty layout with no snap policy; used to assemble the presented side
    /// of a diff, which contributes only frames.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn insert(&mut self, entity: Entity, frame: IRect) {
        self.frames.insert(entity, frame);
    }

    pub(crate) fn get(&self, entity: Entity) -> Option<IRect> {
        self.frames.get(&entity).copied()
    }

    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }

    /// Every Column Tabs bar this layout placed, in column order.
    ///
    /// Only tests read this: the live bar is planned by `ecs::tabs_bar` from the
    /// same [`place_tabs_bar`] inputs, so this record is the frame-side evidence
    /// those inputs produced rather than a second source of layout truth.
    #[cfg(test)]
    pub(crate) fn tabs_bars(&self) -> &[TabsBarRecord] {
        &self.tabs_bars
    }

    #[cfg(test)]
    pub(crate) fn tabs_columns(&self) -> &[TabsColumnSelection] {
        &self.tabs_columns
    }

    #[cfg(test)]
    pub(crate) fn tabs_column(&self, column: ColumnId) -> Option<&TabsColumnSelection> {
        self.tabs_columns
            .iter()
            .find(|selection| selection.column == column)
    }

    /// The members in a stable order, so a diff's output does not depend on the
    /// hash map's iteration order.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (Entity, IRect)> + '_ {
        let mut entries = self
            .frames
            .iter()
            .map(|(entity, frame)| (*entity, *frame))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(entity, _)| entity.index());
        entries.into_iter()
    }

    /// A monotonic version of the snapshot this layout was rendered from.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    #[cfg(test)]
    pub(crate) fn with_version(mut self, version: u64) -> Self {
        self.version = version;
        self
    }

    /// Attaches the snap policy the Diff stage reads. Render sets this while
    /// deriving a target; a hand-built layout (a test fixture) can set it
    /// directly.
    #[cfg(test)]
    pub(crate) fn with_snap_policy(mut self, swiping: bool, vertical_move_threshold: i32) -> Self {
        self.swiping = swiping;
        self.vertical_move_threshold = vertical_move_threshold;
        self
    }

    /// Whether the Space is mid-swipe; every change then goes straight to its
    /// endpoint instead of animating.
    pub(crate) fn swiping(&self) -> bool {
        self.swiping
    }

    /// A vertical move farther than this many points is a parking jump, not a
    /// transition, and goes straight to its endpoint.
    pub(crate) fn vertical_move_threshold(&self) -> i32 {
        self.vertical_move_threshold
    }
}

/// The members whose column is a stack, which changes the off-screen inset.
fn stacked_members(strip: &LayoutStrip) -> EntityHashSet {
    let mut stacked = EntityHashSet::default();
    for column in strip.columns() {
        if column.len() > 1 {
            stacked.extend(column.window_iter());
        }
    }
    stacked
}

fn item_horizontal_cap(
    strip: &LayoutStrip,
    entity: Entity,
    focused: Option<Entity>,
    windows: &EntityHashMap<RenderWindow>,
) -> HorizontalCap {
    // A logical item is constrained by its current visible surface only; a
    // dormant native tab never narrows or widens it.
    let Some(representative) = strip.item_representative(entity, focused) else {
        return HorizontalCap::Unknown;
    };
    windows
        .get(&representative)
        .map_or(HorizontalCap::Unknown, |window| window.horizontal_cap)
}

fn item_vertical_cap(
    strip: &LayoutStrip,
    entity: Entity,
    focused: Option<Entity>,
    windows: &EntityHashMap<RenderWindow>,
) -> VerticalCap {
    // Same rule as the width cap: only the visible surface states a constraint.
    let Some(representative) = strip.item_representative(entity, focused) else {
        return VerticalCap::Unknown;
    };
    windows
        .get(&representative)
        .map_or(VerticalCap::Unknown, |window| window.vertical_cap)
}

fn tabs_item_height(viewport_height: i32, cap: VerticalCap) -> i32 {
    match cap {
        VerticalCap::Bounded(cap) if cap > 0 => cap.min(viewport_height),
        VerticalCap::Unknown | VerticalCap::Unbounded | VerticalCap::Bounded(_) => viewport_height,
    }
}

#[derive(Clone, Debug)]
struct PlannedTabsItem {
    id: StackItemId,
    /// The item's current representative: the only surface that supplies caps.
    representative: Entity,
    /// Every backing window, so a dormant native tab is still positioned behind
    /// the representative.
    members: Vec<Entity>,
    /// The item's padded native minimum height, when the evidence states one.
    vertical_min: Option<i32>,
}

#[derive(Clone, Debug)]
struct PlannedTabsColumn {
    id: ColumnId,
    active_item: StackItemId,
    front_representative: Entity,
    items: Vec<PlannedTabsItem>,
}

/// Whether one item representative may be projected.
///
/// The flag is the layout stage's copy of
/// [`super::participation::Participation::tiling_eligible`]; render never
/// re-derives it from other components. Every eligible-set question in this
/// stage goes through this function or the flag it reads.
fn item_is_eligible(representative: Entity, windows: &EntityHashMap<RenderWindow>) -> bool {
    windows
        .get(&representative)
        .is_some_and(|window| window.tiling_eligible)
}

/// Plans every column that presents in Tabs mode.
///
/// Existing relative positions still supply column x/width and all ordinary
/// Stack behavior; Column Tabs only replaces the y/height of these planned
/// columns. A one-item column is eligible exactly like a multi-item one: the
/// presentation follows the resolved mode, never a column kind.
///
/// Which mode a column presents in comes from [`resolve_column_mode`] alone: an
/// explicit override, the configured default, or — under `auto` — the column's
/// own content. A column told Stack is never planned here, however tall its
/// content is, and a column told Tabs is planned here even when its content fits.
fn planned_tabs_columns(
    strip_entity: Entity,
    strip: &LayoutStrip,
    focus: Option<Entity>,
    remembered: &TabsSelectionState,
    viewport_height: i32,
    default_mode: ColumnDefaultMode,
    windows: &EntityHashMap<RenderWindow>,
) -> Vec<PlannedTabsColumn> {
    if viewport_height <= 0 {
        return Vec::new();
    }
    let eligible = |entity: Entity| item_is_eligible(entity, windows);
    let mut plans = Vec::new();
    for (index, column) in strip.columns().enumerate() {
        let items = column.items();
        let representatives = items
            .iter()
            .filter_map(|item| item.representative(focus))
            .collect::<Vec<_>>();
        if representatives.len() != items.len()
            || !representatives
                .iter()
                .all(|representative| item_is_eligible(*representative, windows))
        {
            continue;
        }
        let Ok(projection) =
            strip.effective_stack_heights_for(index, Some(viewport_height), &eligible)
        else {
            continue;
        };
        if resolve_column_mode(
            strip
                .column_state(index)
                .and_then(|state| state.mode_override),
            default_mode,
            i64::from(projection.content_height),
            i64::from(viewport_height),
        ) == ColumnMode::Stack
        {
            continue;
        }
        let Some(first_representative) = representatives.first().copied() else {
            continue;
        };
        let Some(column_id) = strip.column_id(first_representative) else {
            continue;
        };
        let focused_position =
            focus.and_then(|focused| items.iter().position(|item| item.contains(focused)));
        let remembered_position = remembered
            .get(strip_entity, column_id)
            .and_then(|item| items.iter().position(|candidate| candidate.id() == item));
        let active_position = remembered_position.or(focused_position).unwrap_or(0);
        let Some(active_item) = items.get(active_position) else {
            continue;
        };
        let Some(front_representative) = representatives.get(active_position).copied() else {
            continue;
        };
        plans.push(PlannedTabsColumn {
            id: column_id,
            active_item: active_item.id(),
            front_representative,
            items: items
                .iter()
                .zip(representatives)
                .map(|(item, representative)| PlannedTabsItem {
                    id: item.id(),
                    representative,
                    vertical_min: windows
                        .get(&representative)
                        .and_then(|window| window.vertical_min),
                    members: item.members().to_vec(),
                })
                .collect(),
        });
    }
    plans
}

fn centered_item_frame(
    strip: &LayoutStrip,
    entity: Entity,
    focused: Option<Entity>,
    rect: IRect,
    windows: &EntityHashMap<RenderWindow>,
) -> Option<IRect> {
    let size = checked_frame_size(rect)?;
    let cap = item_horizontal_cap(strip, entity, focused, windows);
    let width = match cap {
        HorizontalCap::Bounded(cap) => cap.min(size.x),
        HorizontalCap::Unbounded => size.x,
        HorizontalCap::Unknown => {
            trace!(
                member = ?entity,
                "horizontal cap unavailable; preserving the full column width"
            );
            size.x
        }
    };
    if width <= 0 || width > size.x {
        return None;
    }
    let remainder = size.x.checked_sub(width)?;
    let x = rect.min.x.checked_add(remainder / 2)?;
    checked_window_frame(Origin::new(x, rect.min.y), Size::new(width, size.y))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the projection inputs are resolved once by the render stage and shared by all members"
)]
fn projected_member_frame(
    entity: Entity,
    item_rect: IRect,
    offset: Origin,
    swiping: bool,
    viewport: IRect,
    stacked: &EntityHashSet,
    windows: &EntityHashMap<RenderWindow>,
    config: &Config,
) -> Option<IRect> {
    let window = windows.get(&entity)?;
    let size = checked_frame_size(item_rect)?;
    // Keep logical positions untouched: parking only replaces the physical
    // projection, using the same sliver geometry as strip overflow.
    let mut strip_position = offset;
    let mut layout_origin = Origin::new(item_rect.min.x, item_rect.min.y);
    let mut projection_swiping = swiping;
    if let Some(side) = window.parking {
        strip_position.x = 0;
        projection_swiping = false;
        let x = match side {
            ParkingSide::Left => viewport.min.x.checked_sub(size.x)?,
            ParkingSide::Right => viewport.max.x,
        };
        layout_origin.x = x;
    }
    let context = StripWindowContext {
        strip_position,
        swiping: projection_swiping,
        stacked: stacked.contains(&entity),
    };
    projected_window_frame(
        layout_origin,
        size,
        context,
        viewport,
        window.horizontal_padding,
        config,
    )
}

/// Derives a Space's target layout from layout state and input state, by value.
///
/// The two geometry functions this composes — [`LayoutStrip::relative_positions`]
/// and [`projected_window_frame`] — are already pure; this only supplies their
/// inputs from a snapshot instead of the `World`.
#[instrument(level = Level::TRACE, skip_all, fields(?focus, ?mode, version))]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "the render inputs are independent by design; grouping them would hide the seam"
)]
pub(crate) fn render_desktop_layout(
    strip_entity: Entity,
    strip: &LayoutStrip,
    focus: Option<Entity>,
    remembered: &TabsSelectionState,
    offset: Origin,
    mode: PositionMode,
    viewport: IRect,
    swiping: bool,
    center_narrow_items: bool,
    windows: &EntityHashMap<RenderWindow>,
    config: &Config,
    version: u64,
) -> DesktopLayout {
    trace!(
        ?focus,
        ?mode,
        ?offset,
        ?viewport,
        "rendering desktop layout"
    );
    let mut layout = DesktopLayout {
        version,
        swiping,
        ..DesktopLayout::default()
    };
    let Some(viewport_size) = checked_frame_size(viewport) else {
        return layout;
    };
    // 80% of the display height: past this a move is a parking jump.
    let Ok(vertical_move_threshold) = i32::try_from(i64::from(viewport_size.y) * 8 / 10) else {
        return layout;
    };
    layout.vertical_move_threshold = vertical_move_threshold;

    let stacked = stacked_members(strip);
    let get_window_frame = |entity: Entity| windows.get(&entity).map(|window| window.frame);
    let get_observed_frame = |entity: Entity| {
        windows
            .get(&entity)
            .and_then(|window| window.observed_frame)
    };
    let relative_positions = strip
        .relative_positions_with_observed(viewport_size.y, &get_window_frame, &get_observed_frame)
        .collect::<Vec<_>>();
    let tabs_plans = if center_narrow_items {
        planned_tabs_columns(
            strip_entity,
            strip,
            focus,
            remembered,
            viewport_size.y,
            config.column_default_mode(),
            windows,
        )
    } else {
        Vec::new()
    };
    let column_tabs = config.column_tabs();
    let bar_height = column_tabs.bar_height_points();
    let bar_position = column_tabs.bar_position;
    let viewport_slot = SlotRect {
        origin: SlotPoint { x: 0, y: 0 },
        width: i64::from(viewport_size.x),
        height: i64::from(viewport_size.y),
    };
    let tabs_entities = tabs_plans
        .iter()
        .flat_map(|column| &column.items)
        .flat_map(|item| item.members.iter().copied())
        .collect::<EntityHashSet>();

    for (entity, rect) in &relative_positions {
        if tabs_entities.contains(entity) {
            continue;
        }
        let Some(item_rect) = (if center_narrow_items {
            centered_item_frame(strip, *entity, focus, *rect, windows)
        } else {
            Some(*rect)
        }) else {
            continue;
        };
        let Some(frame) = projected_member_frame(
            *entity, item_rect, offset, swiping, viewport, &stacked, windows, config,
        ) else {
            continue;
        };
        layout.frames.insert(*entity, frame);
    }

    for column in tabs_plans {
        let Some(column_rect) = column
            .items
            .iter()
            .flat_map(|item| item.members.iter())
            .find_map(|entity| {
                relative_positions
                    .iter()
                    .find_map(|(candidate, rect)| (candidate == entity).then_some(*rect))
            })
        else {
            continue;
        };
        // The bar is Spool-owned chrome outside the window viewport: place it
        // first, then size every item against the height it leaves. A column
        // whose item cannot fit that height keeps the full-height viewport and
        // shows no bar, which is reported rather than silently resized.
        let column_slot = SlotRect {
            origin: SlotPoint {
                x: i64::from(column_rect.min.x),
                y: 0,
            },
            width: i64::from(column_rect.width()),
            height: i64::from(viewport_size.y),
        };
        let minimums = column
            .items
            .iter()
            .filter_map(|item| {
                item.vertical_min
                    .map(|minimum| (item.id, i64::from(minimum)))
            })
            .collect::<Vec<_>>();
        let placement = place_tabs_bar(
            column_slot,
            viewport_slot,
            i64::from(bar_height),
            bar_position,
            minimums.as_slice(),
        );
        let (content_top, content_height, bar, suppressed) = match placement {
            TabsBarPlacement::Placed(slot) => {
                let Ok(content_top) = i32::try_from(slot.content.origin.y) else {
                    continue;
                };
                let Ok(content_height) = i32::try_from(slot.content.height) else {
                    continue;
                };
                let Some(bar) = offset_slot_rect(slot.bar, offset) else {
                    continue;
                };
                (content_top, content_height, Some(bar), None)
            }
            TabsBarPlacement::Suppressed(reason) => (0, viewport_size.y, None, Some(reason)),
        };
        let mut rendered_any = false;
        for item in &column.items {
            let entity = item.representative;
            let cap = item_vertical_cap(strip, entity, focus, windows);
            let height = tabs_item_height(content_height, cap);
            let Some(remaining) = content_height.checked_sub(height) else {
                continue;
            };
            let Some(y) = content_top.checked_add(remaining / 2) else {
                continue;
            };
            let Some(max_y) = y.checked_add(height) else {
                continue;
            };
            let tabs_rect = IRect::new(column_rect.min.x, y, column_rect.max.x, max_y);
            let Some(item_rect) = centered_item_frame(strip, entity, focus, tabs_rect, windows)
            else {
                continue;
            };
            for member in &item.members {
                let Some(frame) = projected_member_frame(
                    *member, item_rect, offset, swiping, viewport, &stacked, windows, config,
                ) else {
                    continue;
                };
                layout.frames.insert(*member, frame);
                rendered_any = true;
            }
        }
        if rendered_any {
            let Some(content) = offset_slot_rect(
                SlotRect {
                    origin: SlotPoint {
                        x: i64::from(column_rect.min.x),
                        y: i64::from(content_top),
                    },
                    width: i64::from(column_rect.width()),
                    height: i64::from(content_height),
                },
                offset,
            ) else {
                continue;
            };
            layout.tabs_bars.push(TabsBarRecord {
                column: column.id,
                bar,
                content,
                suppressed,
                position: bar_position,
            });
            layout.tabs_columns.push(TabsColumnSelection {
                column: column.id,
                active_item: column.active_item,
                front_representative: column.front_representative,
            });
        }
    }
    layout
}

/// Translates a viewport-relative slot rectangle into global coordinates.
fn offset_slot_rect(rect: SlotRect, offset: Origin) -> Option<IRect> {
    let min_x = i32::try_from(rect.origin.x).ok()?.checked_add(offset.x)?;
    let min_y = i32::try_from(rect.origin.y).ok()?.checked_add(offset.y)?;
    let width = i32::try_from(rect.width).ok()?;
    let height = i32::try_from(rect.height).ok()?;
    let max_x = min_x.checked_add(width)?;
    let max_y = min_y.checked_add(height)?;
    Some(IRect::new(min_x, min_y, max_x, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::layout::{Column, HeightConstraint, WidthConstraint, WidthIntent, WindowItem};
    use crate::ecs::window_frame::checked_window_frame;
    use crate::manager::Size;
    use bevy::math::IVec2;
    use bevy::prelude::World;

    /// Two side-by-side 512-wide columns on a 1024-wide display, each holding a
    /// window whose size is its column.
    fn strip_and_windows() -> (LayoutStrip, World, Vec<Entity>) {
        let mut world = World::new();
        let left = world.spawn_empty().id();
        let right = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(left);
        strip.append(right);
        for (entity, width) in [(left, 512), (right, 512)] {
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::Absolute(f64::from(width)))
                .unwrap();
        }
        (strip, world, vec![left, right])
    }

    fn snapshot(windows: &[(Entity, IRect)]) -> EntityHashMap<RenderWindow> {
        let windows = windows
            .iter()
            .map(|(entity, frame)| (*entity, *frame, HorizontalCap::Unbounded))
            .collect::<Vec<_>>();
        snapshot_with_caps(&windows)
    }

    fn snapshot_with_caps(
        windows: &[(Entity, IRect, HorizontalCap)],
    ) -> EntityHashMap<RenderWindow> {
        windows
            .iter()
            .map(|(entity, frame, horizontal_cap)| {
                (
                    *entity,
                    RenderWindow {
                        frame: *frame,
                        observed_frame: Some(*frame),
                        horizontal_padding: 0,
                        horizontal_cap: *horizontal_cap,
                        vertical_cap: VerticalCap::Unbounded,
                        vertical_min: None,
                        tiling_eligible: true,
                        parking: None,
                    },
                )
            })
            .collect()
    }

    fn render(
        strip: &LayoutStrip,
        viewport: IRect,
        offset: Origin,
        windows: &EntityHashMap<RenderWindow>,
        center_narrow_items: bool,
    ) -> DesktopLayout {
        render_desktop_layout(
            Entity::PLACEHOLDER,
            strip,
            None,
            &TabsSelectionState::default(),
            offset,
            PositionMode::Visible,
            viewport,
            false,
            center_narrow_items,
            windows,
            &Config::default(),
            0,
        )
    }

    fn render_with_focus(
        strip: &LayoutStrip,
        focus: Option<Entity>,
        viewport: IRect,
        windows: &EntityHashMap<RenderWindow>,
        center_narrow_items: bool,
    ) -> DesktopLayout {
        render_desktop_layout(
            Entity::PLACEHOLDER,
            strip,
            focus,
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            viewport,
            false,
            center_narrow_items,
            windows,
            &Config::default(),
            0,
        )
    }

    fn render_with_columns_config(
        strip: &LayoutStrip,
        viewport: IRect,
        windows: &EntityHashMap<RenderWindow>,
        column_tabs: &str,
    ) -> DesktopLayout {
        let config = Config::try_from(column_tabs).expect("test configuration");
        render_desktop_layout(
            Entity::PLACEHOLDER,
            strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            viewport,
            false,
            true,
            windows,
            &config,
            0,
        )
    }

    fn stacked_strip(entities: &[Entity]) -> LayoutStrip {
        let mut strip = LayoutStrip::default();
        strip.append(entities[0]);
        for entity in &entities[1..] {
            strip.append(*entity);
            strip.stack(*entity).unwrap();
        }
        let id = strip.column_id(entities[0]).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        strip
    }

    fn set_custom_heights(strip: &mut LayoutStrip, heights: &[(i32, i32)]) {
        strip.initialize_height_policy(0, false).unwrap();
        let item_ids = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        for (item, (min, max)) in item_ids.into_iter().zip(heights.iter().copied()) {
            strip
                .set_native_height_constraint(
                    item,
                    Some(HeightConstraint {
                        min,
                        max: max.max(min),
                    }),
                )
                .unwrap();
        }
    }

    fn tabs_snapshot(
        entities: &[Entity],
        caps: &[(VerticalCap, HorizontalCap)],
    ) -> EntityHashMap<RenderWindow> {
        entities
            .iter()
            .zip(caps.iter().copied())
            .map(|(entity, (vertical_cap, horizontal_cap))| {
                (
                    *entity,
                    RenderWindow {
                        frame: IRect::new(0, 0, 900, 900),
                        observed_frame: Some(IRect::new(0, 0, 900, 900)),
                        horizontal_padding: 0,
                        horizontal_cap,
                        vertical_cap,
                        vertical_min: None,
                        tiling_eligible: true,
                        parking: None,
                    },
                )
            })
            .collect()
    }

    fn tabs_snapshot_with_minima(
        entities: &[Entity],
        caps: &[(VerticalCap, HorizontalCap)],
        minima: &[Option<i32>],
    ) -> EntityHashMap<RenderWindow> {
        let mut snapshot = tabs_snapshot(entities, caps);
        for (entity, minimum) in entities.iter().zip(minima.iter().copied()) {
            if let Some(window) = snapshot.get_mut(entity) {
                window.vertical_min = minimum;
            }
        }
        snapshot
    }

    fn single_column(entity: Entity, width: i32) -> LayoutStrip {
        let mut strip = LayoutStrip::default();
        strip.append(entity);
        let id = strip.column_id(entity).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(f64::from(width)))
            .unwrap();
        strip
    }

    /// Stack membership is captured once per column: every member of a stacked
    /// column shares the off-screen inset rule, and a single-window column does
    /// not.
    #[test]
    fn stacked_membership_is_captured_once_per_column() {
        let mut world = World::new();
        let a = world.spawn_empty().id();
        let b = world.spawn_empty().id();
        let c = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(a);
        strip.append(b);
        strip.append(c);
        strip.stack(b).unwrap();
        let stacked = stacked_members(&strip);
        assert!(stacked.contains(&a));
        assert!(stacked.contains(&b));
        assert!(!stacked.contains(&c));
    }

    #[test]
    fn renders_every_member_of_the_strip_as_one_layout() {
        let (strip, _world, entities) = strip_and_windows();
        let viewport = IRect::new(0, 0, 1024, 768);
        let windows = snapshot(&[
            (entities[0], IRect::new(0, 0, 512, 768)),
            (entities[1], IRect::new(512, 0, 1024, 768)),
        ]);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            Some(entities[0]),
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            viewport,
            false,
            false,
            &windows,
            &config,
            7,
        );
        assert_eq!(layout.len(), 2);
        assert_eq!(layout.get(entities[0]), Some(IRect::new(0, 0, 512, 768)));
        assert_eq!(layout.get(entities[1]), Some(IRect::new(512, 0, 1024, 768)));
        assert_eq!(layout.version(), 7);
        assert!(!layout.swiping());
    }

    /// The retained strip offset is an input: shifting it translates the whole
    /// layout without the strip's own state changing.
    #[test]
    fn the_retained_offset_translates_the_whole_layout() {
        let (strip, _world, entities) = strip_and_windows();
        let viewport = IRect::new(0, 0, 1024, 768);
        let windows = snapshot(&[
            (entities[0], IRect::new(0, 0, 512, 768)),
            (entities[1], IRect::new(512, 0, 1024, 768)),
        ]);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(-600, 0),
            PositionMode::Visible,
            viewport,
            false,
            false,
            &windows,
            &config,
            0,
        );
        // The left column leaves the viewport, so it collapses to the sliver the
        // projection draws at the left edge; the right column is visible and
        // translated by the offset.
        let right = layout.get(entities[1]).expect("right column is visible");
        assert_eq!(right.min.x, 512 - 600);
    }

    /// An ineligible member (no positive size) is absent from the layout rather
    /// than rendered at a zero-size rectangle.
    #[test]
    fn an_unrepresentable_member_is_left_out() {
        let (strip, _world, entities) = strip_and_windows();
        let viewport = IRect::new(0, 0, 1024, 768);
        let windows = snapshot(&[
            (entities[0], IRect::new(0, 0, 512, 768)),
            (entities[1], IRect::new(512, 0, 1024, 0)),
        ]);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            viewport,
            false,
            false,
            &windows,
            &config,
            0,
        );
        assert!(layout.get(entities[1]).is_none());
    }

    /// A parked tile is projected against its display edge with the strip offset
    /// removed, not against its layout column.
    #[test]
    fn a_parked_tile_projects_against_its_display_edge() {
        let (strip, _world, entities) = strip_and_windows();
        let viewport = IRect::new(0, 0, 1024, 768);
        let mut windows = snapshot(&[
            (entities[0], IRect::new(0, 0, 512, 768)),
            (entities[1], IRect::new(512, 0, 1024, 768)),
        ]);
        windows.get_mut(&entities[1]).unwrap().parking = Some(ParkingSide::Right);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(100, 0),
            PositionMode::Visible,
            viewport,
            true,
            false,
            &windows,
            &config,
            0,
        );
        // Parked right: the frame is the right-edge sliver, projected with the
        // strip offset ignored.
        let parked = layout.get(entities[1]).expect("parked tile is projected");
        let expected = viewport.max.x - config.sliver_width() + config.edge_padding().1;
        assert_eq!(parked.min.x, expected);
        assert_eq!(parked.width(), 512);
    }

    /// The snap policy travels with the target: swiping and the 80% threshold.
    #[test]
    fn the_layout_carries_the_snap_policy() {
        let (strip, _world, entities) = strip_and_windows();
        let viewport = IRect::new(0, 0, 1024, 768);
        let windows = snapshot(&[
            (entities[0], IRect::new(0, 0, 512, 768)),
            (entities[1], IRect::new(512, 0, 1024, 768)),
        ]);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Packed,
            viewport,
            true,
            false,
            &windows,
            &config,
            0,
        );
        assert!(layout.swiping());
        assert_eq!(layout.vertical_move_threshold(), 614);
    }

    /// The snapshot's checked frame is what the solve reads; a window whose
    /// snapshot frame is unrepresentable is not rendered even when the strip
    /// still lists it.
    #[test]
    fn the_snapshot_frame_drives_eligibility() {
        let (strip, _world, entities) = strip_and_windows();
        assert!(checked_window_frame(IVec2::new(0, 0), Size::new(0, 10)).is_none());
        let viewport = IRect::new(0, 0, 1024, 768);
        let windows = snapshot(&[(entities[0], IRect::new(0, 0, 512, 768))]);
        let config = Config::default();
        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(0, 0),
            PositionMode::Visible,
            viewport,
            false,
            false,
            &windows,
            &config,
            0,
        );
        assert_eq!(layout.len(), 1);
        assert!(layout.get(entities[1]).is_none());
    }

    #[test]
    fn enabled_centers_a_narrow_item_in_its_column() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let windows = snapshot_with_caps(&[(
            window,
            IRect::new(0, 0, 900, 768),
            HorizontalCap::Bounded(600),
        )]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(window), Some(IRect::new(150, 0, 750, 768)));
    }

    #[test]
    fn enabled_centers_a_small_member_in_a_shared_stack_column() {
        let mut world = World::new();
        let narrow = world.spawn_empty().id();
        let wide = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(narrow);
        strip.append(wide);
        strip.stack(wide).unwrap();
        let id = strip.column_id(narrow).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        let windows = snapshot_with_caps(&[
            (
                narrow,
                IRect::new(0, 0, 900, 384),
                HorizontalCap::Bounded(600),
            ),
            (wide, IRect::new(0, 384, 900, 768), HorizontalCap::Unbounded),
        ]);

        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );

        assert_eq!(layout.get(narrow), Some(IRect::new(150, 0, 750, 384)));
        assert_eq!(layout.get(wide), Some(IRect::new(0, 384, 900, 768)));
    }

    #[test]
    fn tabsfill_after_an_unsupported_width_column_emits_one_shared_tabs_frame() {
        let mut world = World::new();
        let bad = world.spawn_empty().id();
        let tall = world.spawn_batch(vec![(), (), ()]).collect::<Vec<_>>();
        let mut strip = LayoutStrip::default();
        strip.append(bad);
        strip.append(tall[0]);
        strip.append(tall[1]);
        strip.stack(tall[1]).unwrap();
        strip.append(tall[2]);
        strip.stack(tall[2]).unwrap();
        for (column, width) in [(0, 320.0), (1, 700.0)] {
            let id = strip.column_state(column).unwrap().id;
            strip
                .set_width_intent(id, WidthIntent::Absolute(width))
                .unwrap();
        }
        let bad_id = strip.column_state(0).unwrap().id;
        strip
            .set_column_constraints(bad_id, vec![WidthConstraint::Unsupported])
            .unwrap();
        let item_ids = strip
            .column_height_items(1)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        for item_id in item_ids {
            strip
                .set_native_height_constraint(
                    item_id,
                    Some(HeightConstraint { min: 547, max: 547 }),
                )
                .unwrap();
        }

        let mut snapshot_windows =
            vec![(bad, IRect::new(0, 0, 320, 914), HorizontalCap::Unbounded)];
        snapshot_windows.extend(tall.iter().map(|entity| {
            (
                *entity,
                IRect::new(320, 0, 1020, 914),
                HorizontalCap::Unbounded,
            )
        }));
        let windows = snapshot_with_caps(&snapshot_windows);
        let mut windows = windows;
        for entity in &tall {
            windows.get_mut(entity).unwrap().vertical_cap = VerticalCap::Bounded(547);
        }

        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 914),
            Origin::new(0, 0),
            &windows,
            true,
        );

        let frames = tall
            .iter()
            .map(|entity| layout.get(*entity).expect("tabs frame"))
            .collect::<Vec<_>>();
        assert!(frames.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(frames[0].min.x, 320);
        assert_eq!(frames[0].width(), 700);
        assert!(layout.get(bad).is_none());
        assert_eq!(layout.tabs_columns.len(), 1);
    }

    #[test]
    fn centering_is_relative_to_the_column_then_translated_by_strip_offset() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(first);
        strip.append(second);
        for (entity, width) in [(first, 300), (second, 900)] {
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::Absolute(f64::from(width)))
                .unwrap();
        }
        let windows = snapshot_with_caps(&[
            (first, IRect::new(0, 0, 300, 768), HorizontalCap::Unbounded),
            (
                second,
                IRect::new(300, 0, 1200, 768),
                HorizontalCap::Bounded(600),
            ),
        ]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1600, 768),
            Origin::new(40, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(second), Some(IRect::new(490, 0, 1090, 768)));
    }

    #[test]
    fn cap_equal_to_or_larger_than_the_column_keeps_the_full_width() {
        let mut world = World::new();
        let equal = world.spawn_empty().id();
        let larger = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(equal);
        strip.append(larger);
        for entity in [equal, larger] {
            let id = strip.column_id(entity).unwrap();
            strip
                .set_width_intent(id, WidthIntent::Absolute(900.0))
                .unwrap();
        }
        let windows = snapshot_with_caps(&[
            (
                equal,
                IRect::new(0, 0, 900, 768),
                HorizontalCap::Bounded(900),
            ),
            (
                larger,
                IRect::new(900, 0, 1800, 768),
                HorizontalCap::Bounded(1200),
            ),
        ]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 2200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(equal), Some(IRect::new(0, 0, 900, 768)));
        assert_eq!(layout.get(larger), Some(IRect::new(900, 0, 1800, 768)));
    }

    #[test]
    fn an_unbounded_item_keeps_the_full_column_width() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let windows =
            snapshot_with_caps(&[(window, IRect::new(0, 0, 900, 768), HorizontalCap::Unbounded)]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(window), Some(IRect::new(0, 0, 900, 768)));
    }

    #[test]
    fn an_odd_remainder_leaves_the_extra_point_on_the_right() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 901);
        let windows = snapshot_with_caps(&[(
            window,
            IRect::new(0, 0, 901, 768),
            HorizontalCap::Bounded(800),
        )]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        let frame = layout.get(window).unwrap();
        assert_eq!(frame.min.x, 50);
        assert_eq!(frame.max.x, 850);
        assert_eq!(901 - frame.width(), 101);
    }

    #[test]
    fn a_tab_item_uses_only_the_current_representatives_cap() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[first, second]).unwrap(),
        ]));
        let id = strip.column_id(first).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        let windows = snapshot_with_caps(&[
            (
                first,
                IRect::new(0, 0, 900, 768),
                HorizontalCap::Bounded(600),
            ),
            (
                second,
                IRect::new(0, 0, 900, 768),
                HorizontalCap::Bounded(900),
            ),
        ]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(first), Some(IRect::new(150, 0, 750, 768)));
        assert_eq!(
            layout.get(second),
            layout.get(first),
            "every backing surface gets the item's one geometry"
        );

        // Confirming the other tab changes the item's facts, never its identity.
        let focused = render_with_focus(
            &strip,
            Some(second),
            IRect::new(0, 0, 1200, 768),
            &windows,
            true,
        );
        assert_eq!(focused.get(first), Some(IRect::new(0, 0, 900, 768)));
    }

    #[test]
    fn dormant_tab_caps_do_not_widen_the_item() {
        let mut world = World::new();
        let bounded = world.spawn_empty().id();
        let unbounded = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[bounded, unbounded]).unwrap(),
        ]));
        let id = strip.column_id(bounded).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        let windows = snapshot_with_caps(&[
            (
                bounded,
                IRect::new(0, 0, 900, 768),
                HorizontalCap::Bounded(600),
            ),
            (
                unbounded,
                IRect::new(0, 0, 900, 768),
                HorizontalCap::Unbounded,
            ),
        ]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(bounded), Some(IRect::new(150, 0, 750, 768)));
        assert_eq!(layout.get(unbounded), layout.get(bounded));

        // Only the confirmed representative's unbounded cap opens the item up.
        let focused = render_with_focus(
            &strip,
            Some(unbounded),
            IRect::new(0, 0, 1200, 768),
            &windows,
            true,
        );
        assert_eq!(focused.get(bounded), Some(IRect::new(0, 0, 900, 768)));
    }

    #[test]
    fn unknown_cap_is_a_full_width_fail_safe() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let windows =
            snapshot_with_caps(&[(window, IRect::new(0, 0, 900, 768), HorizontalCap::Unknown)]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(window), Some(IRect::new(0, 0, 900, 768)));
    }

    #[test]
    fn each_stack_item_uses_its_own_cap_without_changing_flex_geometry() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append(first);
        strip.append(second);
        strip.stack(second).unwrap();
        let id = strip.column_id(first).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        let windows = snapshot_with_caps(&[
            (
                first,
                IRect::new(0, 0, 900, 384),
                HorizontalCap::Bounded(600),
            ),
            (
                second,
                IRect::new(0, 384, 900, 768),
                HorizontalCap::Bounded(900),
            ),
        ]);
        let baseline = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            false,
        );
        let centered = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        let first_baseline = baseline.get(first).unwrap();
        let second_baseline = baseline.get(second).unwrap();
        assert_eq!(centered.get(first), Some(IRect::new(150, 0, 750, 384)));
        assert_eq!(centered.get(second), Some(IRect::new(0, 384, 900, 768)));
        assert_eq!(centered.get(first).unwrap().min.y, first_baseline.min.y);
        assert_eq!(
            centered.get(first).unwrap().height(),
            first_baseline.height()
        );
        assert_eq!(centered.get(second).unwrap().min.y, second_baseline.min.y);
        assert_eq!(
            centered.get(second).unwrap().height(),
            second_baseline.height()
        );
    }

    #[test]
    fn disabled_centering_ignores_the_cap_and_preserves_the_old_layout() {
        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let bounded = snapshot_with_caps(&[(
            window,
            IRect::new(0, 0, 900, 768),
            HorizontalCap::Bounded(600),
        )]);
        let unbounded =
            snapshot_with_caps(&[(window, IRect::new(0, 0, 900, 768), HorizontalCap::Unbounded)]);
        let viewport = IRect::new(0, 0, 1200, 768);
        let bounded_layout = render(&strip, viewport, Origin::new(40, 0), &bounded, false);
        let unbounded_layout = render(&strip, viewport, Origin::new(40, 0), &unbounded, false);
        assert_eq!(
            bounded_layout.entries().collect::<Vec<_>>(),
            unbounded_layout.entries().collect::<Vec<_>>()
        );
        assert_eq!(
            bounded_layout.get(window),
            Some(IRect::new(40, 0, 940, 768))
        );
    }

    #[test]
    fn padding_is_added_to_the_cap_exactly_once() {
        use crate::manager::WindowSizeRange;

        let cap = padded_horizontal_cap(
            NativeWindowSizeRange::Known(WindowSizeRange {
                min: Size::new(100, 0),
                max: Size::new(600, 800),
            }),
            10,
        );
        assert_eq!(cap, HorizontalCap::Bounded(620));

        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let mut windows = snapshot_with_caps(&[(
            window,
            IRect::new(0, 0, 900, 768),
            HorizontalCap::Bounded(620),
        )]);
        windows.get_mut(&window).unwrap().horizontal_padding = 10;
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(window), Some(IRect::new(140, 0, 760, 768)));
    }

    #[test]
    fn zero_native_range_preserves_the_full_column() {
        use crate::manager::WindowSizeRange;

        let cap = padded_horizontal_cap(
            NativeWindowSizeRange::Known(WindowSizeRange {
                min: Size::new(0, 0),
                max: Size::new(0, 800),
            }),
            10,
        );
        assert_eq!(cap, HorizontalCap::Unknown);

        let mut world = World::new();
        let window = world.spawn_empty().id();
        let strip = single_column(window, 900);
        let windows = snapshot_with_caps(&[(window, IRect::new(0, 0, 900, 768), cap)]);
        let layout = render(
            &strip,
            IRect::new(0, 0, 1200, 768),
            Origin::new(0, 0),
            &windows,
            true,
        );
        assert_eq!(layout.get(window), Some(IRect::new(0, 0, 900, 768)));
    }

    #[test]
    fn malformed_or_overflowing_caps_are_unknown() {
        use crate::manager::WindowSizeRange;

        assert_eq!(
            padded_horizontal_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(-1, 0),
                    max: Size::new(600, 800),
                }),
                10,
            ),
            HorizontalCap::Unknown
        );
        assert_eq!(
            padded_horizontal_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(0, 0),
                    max: Size::new(-1, 800),
                }),
                10,
            ),
            HorizontalCap::Unknown
        );
        assert_eq!(
            padded_horizontal_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(700, 0),
                    max: Size::new(600, 800),
                }),
                0,
            ),
            HorizontalCap::Unknown
        );
        assert_eq!(
            padded_horizontal_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(0, 0),
                    max: Size::new(i32::MAX - 1, 800),
                }),
                1,
            ),
            HorizontalCap::Unknown
        );
        assert_eq!(
            padded_horizontal_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(0, 0),
                    max: Size::new(600, 800),
                }),
                -1,
            ),
            HorizontalCap::Unknown
        );
    }

    #[test]
    fn exact_viewport_content_remains_an_ordinary_stack() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(&mut strip, &[(300, 300), (300, 300), (300, 300)]);
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
            ],
        );

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);

        assert_eq!(layout.get(entities[0]), Some(IRect::new(0, 0, 900, 300)));
        assert_eq!(layout.get(entities[1]), Some(IRect::new(0, 300, 900, 600)));
        assert_eq!(layout.get(entities[2]), Some(IRect::new(0, 600, 900, 900)));
        assert!(layout.tabs_columns().is_empty());
    }

    #[test]
    fn overflow_tabs_each_item_with_its_own_height_cap() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Bounded(600), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(900), HorizontalCap::Unbounded),
            ],
        );

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);

        // Every item is centred in the 872pt window viewport the 28pt bar
        // leaves, and capped at its own native maximum.
        assert_eq!(layout.get(entities[0]), Some(IRect::new(0, 136, 900, 736)));
        assert_eq!(layout.get(entities[1]), Some(IRect::new(0, 286, 900, 586)));
        assert_eq!(layout.get(entities[2]), Some(IRect::new(0, 0, 900, 872)));
        let selection = layout
            .tabs_column(strip.column_id(entities[0]).unwrap())
            .unwrap();
        assert_eq!(
            selection.active_item,
            strip.column_height_items(0).unwrap()[0].id()
        );
        assert_eq!(selection.front_representative, entities[0]);
    }

    #[test]
    fn remembered_tabs_selection_beats_focus_and_preserves_front_metadata() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let strip_entity = world.spawn_empty().id();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        let item_ids = strip
            .column_height_items(0)
            .unwrap()
            .iter()
            .map(WindowItem::id)
            .collect::<Vec<_>>();
        let column = strip.column_id(entities[0]).unwrap();
        let mut remembered = TabsSelectionState::default();
        assert!(remembered.set(strip_entity, column, item_ids[2]));
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Bounded(600), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(900), HorizontalCap::Unbounded),
            ],
        );

        let layout = render_desktop_layout(
            strip_entity,
            &strip,
            Some(entities[1]),
            &remembered,
            Origin::new(0, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1200, 900),
            false,
            true,
            &windows,
            &Config::default(),
            0,
        );
        let selection = layout.tabs_column(column).unwrap();
        assert_eq!(selection.active_item, item_ids[2]);
        assert_eq!(selection.front_representative, entities[2]);

        let ordinary_stack = render_desktop_layout(
            strip_entity,
            &strip,
            Some(entities[1]),
            &remembered,
            Origin::new(0, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1200, 900),
            false,
            false,
            &windows,
            &Config::default(),
            1,
        );
        assert!(
            ordinary_stack.tabs_columns().is_empty(),
            "remembered selection is not consumed outside an actual TabsFill"
        );

        let repeated = render_desktop_layout(
            strip_entity,
            &strip,
            Some(entities[1]),
            &remembered,
            Origin::new(0, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1200, 900),
            false,
            true,
            &windows,
            &Config::default(),
            2,
        );
        assert_eq!(
            repeated.tabs_column(column).unwrap().active_item,
            item_ids[2],
            "a rerender must not reset remembered selection to first or focus"
        );
    }

    /// Three 400pt items overflow a 900pt viewport, so the column is Column Tabs
    /// and gets a bar.
    fn overflowing_column() -> (LayoutStrip, Vec<Entity>, EntityHashMap<RenderWindow>) {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (400, i32::MAX), (400, i32::MAX)],
        );
        let windows = tabs_snapshot(
            &entities,
            &[(VerticalCap::Unbounded, HorizontalCap::Unbounded); 3],
        );
        (strip, entities, windows)
    }

    #[test]
    fn a_bottom_bar_takes_its_height_off_the_window_viewport() {
        let (strip, entities, windows) = overflowing_column();
        let layout = render_with_columns_config(
            &strip,
            IRect::new(0, 0, 1_000, 900),
            &windows,
            r#"{"column_tabs": {"bar_position": "bottom", "bar_height": 40, "icon_size": 20}}"#,
        );
        let bars = layout.tabs_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(
            bars[0].bar,
            Some(IRect::new(0, 860, 900, 900)),
            "a bottom bar sits on the viewport's bottom edge, as wide as its column"
        );
        assert_eq!(bars[0].content, IRect::new(0, 0, 900, 860));
        assert_eq!(bars[0].position.as_str(), "bottom");
        for entity in &entities {
            assert_eq!(
                layout.get(*entity),
                Some(IRect::new(0, 0, 900, 860)),
                "every item fills the window viewport, never the bar's rows"
            );
        }
    }

    #[test]
    fn a_top_bar_takes_the_same_height_off_the_top_of_the_window_viewport() {
        let (strip, entities, windows) = overflowing_column();
        let layout = render_with_columns_config(
            &strip,
            IRect::new(0, 0, 1_000, 900),
            &windows,
            r#"{"column_tabs": {"bar_position": "top", "bar_height": 40, "icon_size": 20}}"#,
        );
        let bars = layout.tabs_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(
            bars[0].bar,
            Some(IRect::new(0, 0, 900, 40)),
            "a top bar sits on the viewport's top edge"
        );
        assert_eq!(bars[0].content, IRect::new(0, 40, 900, 900));
        assert_eq!(bars[0].position.as_str(), "top");
        for entity in &entities {
            assert_eq!(
                layout.get(*entity),
                Some(IRect::new(0, 40, 900, 900)),
                "the window viewport starts below the bar"
            );
        }
    }

    #[test]
    fn an_item_too_tall_for_the_reduced_viewport_keeps_full_height_and_hides_the_bar() {
        let (strip, entities, _) = overflowing_column();
        // Every item can be 880pt tall natively, but the 28pt default bar over
        // this 900pt viewport would leave only 872pt.
        let windows = tabs_snapshot_with_minima(
            &entities,
            &[(VerticalCap::Unbounded, HorizontalCap::Unbounded); 3],
            &[Some(880), Some(880), Some(880)],
        );
        let layout =
            render_with_columns_config(&strip, IRect::new(0, 0, 1_000, 900), &windows, "{}");
        let bars = layout.tabs_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(
            bars[0].bar, None,
            "a bar that would leave an item less than its native minimum is hidden"
        );
        assert!(matches!(
            bars[0].suppressed,
            Some(
                crate::column_tabs::TabsBarSuppressed::NativeMinimumExceedsContent {
                    minimum: 880,
                    content_height: 872,
                    ..
                }
            )
        ));
        assert_eq!(bars[0].content, IRect::new(0, 0, 900, 900));
        for entity in &entities {
            assert_eq!(
                layout.get(*entity),
                Some(IRect::new(0, 0, 900, 900)),
                "the fallback keeps the safe full-height presentation"
            );
        }
    }

    #[test]
    fn unbounded_unknown_and_malformed_vertical_caps_fill_the_viewport() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );

        for cap in [
            VerticalCap::Unbounded,
            VerticalCap::Unknown,
            VerticalCap::Bounded(0),
            VerticalCap::Bounded(-1),
        ] {
            let windows = tabs_snapshot(
                &entities,
                &[
                    (cap, HorizontalCap::Unbounded),
                    (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                    (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                ],
            );
            let layout =
                render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);
            // The Column Tabs bar takes 28pt off the bottom of the 900pt
            // viewport, so an item with no usable cap fills 872pt.
            assert_eq!(
                layout.get(entities[0]),
                Some(IRect::new(0, 0, 900, 872)),
                "unexpected frame for {cap:?}"
            );
        }
    }

    #[test]
    fn tabs_width_is_independent_from_vertical_centering() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Bounded(600), HorizontalCap::Bounded(600)),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);

        // 600pt tall item, 300pt wide, centred in the 872pt window viewport
        // that the 28pt bar leaves below a 900pt display viewport.
        assert_eq!(
            layout.get(entities[0]),
            Some(IRect::new(150, 136, 750, 736))
        );
    }

    #[test]
    fn disabled_tabs_modes_keep_the_scrollable_stack_frames() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Bounded(600), HorizontalCap::Bounded(600)),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, false);

        assert_eq!(layout.get(entities[0]), Some(IRect::new(0, 0, 900, 400)));
        assert_eq!(layout.get(entities[1]), Some(IRect::new(0, 400, 900, 700)));
        assert_eq!(layout.get(entities[2]), Some(IRect::new(0, 700, 900, 950)));
        assert!(layout.tabs_columns().is_empty());
    }

    #[test]
    fn nested_native_tabs_share_one_tabs_frame_and_one_front_representative() {
        let mut world = World::new();
        let first_tab = world.spawn_empty().id();
        let second_tab = world.spawn_empty().id();
        let other = world.spawn_empty().id();
        let entities = [first_tab, second_tab, other];
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[first_tab, second_tab]).unwrap(),
            WindowItem::single(other),
        ]));
        let id = strip.column_id(first_tab).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        set_custom_heights(&mut strip, &[(500, i32::MAX), (500, i32::MAX)]);
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);
        assert_eq!(layout.get(first_tab), layout.get(second_tab));
        assert_eq!(layout.get(first_tab), layout.get(other));
        let selection = layout.tabs_columns()[0];
        assert_eq!(
            selection.active_item,
            strip.column_height_items(0).unwrap()[0].id()
        );
        assert_eq!(selection.front_representative, first_tab);

        let focused = render_with_focus(
            &strip,
            Some(second_tab),
            IRect::new(0, 0, 1200, 900),
            &windows,
            true,
        );
        assert_eq!(focused.tabs_columns()[0].front_representative, second_tab);

        let focused_other = render_with_focus(
            &strip,
            Some(other),
            IRect::new(0, 0, 1200, 900),
            &windows,
            true,
        );
        assert_eq!(
            focused_other.tabs_columns()[0].active_item,
            strip.column_height_items(0).unwrap()[1].id()
        );
        assert_eq!(focused_other.tabs_columns()[0].front_representative, other);
    }

    #[test]
    fn native_vertical_caps_follow_the_current_representative() {
        use crate::manager::WindowSizeRange;

        assert_eq!(
            padded_vertical_cap(
                NativeWindowSizeRange::Known(WindowSizeRange {
                    min: Size::new(100, 100),
                    max: Size::new(800, 600),
                }),
                10,
            ),
            VerticalCap::Bounded(620)
        );
        assert_eq!(
            padded_vertical_cap(NativeWindowSizeRange::KnownUnbounded, 10),
            VerticalCap::Unbounded
        );
        assert_eq!(
            padded_vertical_cap(NativeWindowSizeRange::Unknown, 10),
            VerticalCap::Unknown
        );

        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let third = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::of_items(vec![
            WindowItem::group(&[first, second]).unwrap(),
            WindowItem::single(third),
        ]));
        let id = strip.column_id(first).unwrap();
        strip
            .set_width_intent(id, WidthIntent::Absolute(900.0))
            .unwrap();
        set_custom_heights(&mut strip, &[(500, i32::MAX), (500, i32::MAX)]);
        let mut windows = tabs_snapshot(
            &[first, second, third],
            &[
                (VerticalCap::Bounded(300), HorizontalCap::Unbounded),
                (VerticalCap::Bounded(500), HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );
        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);
        assert_eq!(layout.get(first), Some(IRect::new(0, 286, 900, 586)));
        assert_eq!(layout.get(second), layout.get(first));

        // A dormant tab's own cap never reaches the item.
        windows.get_mut(&second).unwrap().vertical_cap = VerticalCap::Unbounded;
        let dormant = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);
        assert_eq!(dormant.get(first), Some(IRect::new(0, 286, 900, 586)));

        // Confirming it makes it the representative, and only then may the item
        // grow to that surface's cap.
        let switched = render_with_focus(
            &strip,
            Some(second),
            IRect::new(0, 0, 1200, 900),
            &windows,
            true,
        );
        assert_eq!(switched.get(first), Some(IRect::new(0, 0, 900, 872)));
        assert_eq!(switched.get(second), switched.get(first));
    }

    #[test]
    fn ineligible_members_do_not_enter_tabs_geometry() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        let mut windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );
        windows.get_mut(&entities[1]).unwrap().tiling_eligible = false;

        let layout = render_with_focus(&strip, None, IRect::new(0, 0, 1200, 900), &windows, true);

        assert!(layout.tabs_columns().is_empty());
        assert_eq!(layout.get(entities[0]), Some(IRect::new(0, 0, 900, 400)));
        assert_eq!(layout.get(entities[2]), Some(IRect::new(0, 700, 900, 950)));
    }

    #[test]
    fn tabs_ignores_column_scroll_but_keeps_the_strip_offset() {
        let mut world = World::new();
        let entities = (0..3).map(|_| world.spawn_empty().id()).collect::<Vec<_>>();
        let mut strip = stacked_strip(&entities);
        set_custom_heights(
            &mut strip,
            &[(400, i32::MAX), (300, i32::MAX), (250, i32::MAX)],
        );
        strip.set_scroll_offset_y(0, 420).unwrap();
        let windows = tabs_snapshot(
            &entities,
            &[
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
                (VerticalCap::Unbounded, HorizontalCap::Unbounded),
            ],
        );

        let layout = render_desktop_layout(
            Entity::PLACEHOLDER,
            &strip,
            None,
            &TabsSelectionState::default(),
            Origin::new(40, 0),
            PositionMode::Visible,
            IRect::new(0, 0, 1200, 900),
            false,
            true,
            &windows,
            &Config::default(),
            0,
        );

        assert_eq!(layout.get(entities[0]), Some(IRect::new(40, 0, 940, 872)));
        assert_eq!(strip.scroll_offset_y(0), Some(420));
    }
}
