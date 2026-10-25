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

use crate::config::Config;
use crate::ecs::NativeWindowSizeRange;
use crate::ecs::layout::{Column, LayoutStrip, StripWindowContext, projected_window_frame};
use crate::ecs::tiled_visibility::ParkingSide;
use crate::ecs::window_frame::{checked_frame_size, checked_window_frame};
use crate::manager::{Origin, Size};
use crate::position::PositionMode;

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
            NativeWindowSizeRange::Unknown => HorizontalCap::Unknown,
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

/// One strip member's geometry as Render sees it, by value.
///
/// The frame is the member's checked current frame (its `Bounds` supply the size
/// the column/stack solve reads); padding and parking come from the member's own
/// state, never from the `World`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RenderWindow {
    /// The member's current frame, already checked for a positive size.
    pub frame: IRect,
    /// The horizontal padding this window's geometry is reported in.
    pub horizontal_padding: i32,
    /// The member's padded native maximum, used only by Enabled centering.
    pub horizontal_cap: HorizontalCap,
    /// Parking when the member is a detached tile.
    pub parking: Option<ParkingSide>,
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
#[derive(Clone, Debug, Default)]
pub(crate) struct DesktopLayout {
    frames: EntityHashMap<IRect>,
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
        if let Column::Stack(items) = column {
            for item in items {
                stacked.extend(item.window_iter());
            }
        }
    }
    stacked
}

fn item_horizontal_cap(
    strip: &LayoutStrip,
    entity: Entity,
    windows: &EntityHashMap<RenderWindow>,
) -> HorizontalCap {
    let Some(members) = strip.item_members(entity) else {
        return HorizontalCap::Unknown;
    };
    let mut finite_min = None;
    let mut saw_unbounded = false;
    for &member in members {
        let Some(window) = windows.get(&member) else {
            return HorizontalCap::Unknown;
        };
        match window.horizontal_cap {
            HorizontalCap::Unknown => return HorizontalCap::Unknown,
            HorizontalCap::Unbounded => saw_unbounded = true,
            HorizontalCap::Bounded(cap) => {
                finite_min = Some(finite_min.map_or(cap, |minimum: i32| minimum.min(cap)));
            }
        }
    }
    if saw_unbounded {
        HorizontalCap::Unbounded
    } else {
        finite_min.map_or(HorizontalCap::Unknown, HorizontalCap::Bounded)
    }
}

fn centered_item_frame(
    strip: &LayoutStrip,
    entity: Entity,
    rect: IRect,
    windows: &EntityHashMap<RenderWindow>,
) -> Option<IRect> {
    let size = checked_frame_size(rect)?;
    let cap = item_horizontal_cap(strip, entity, windows);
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

/// Derives a Space's target layout from layout state and input state, by value.
///
/// The two geometry functions this composes — [`LayoutStrip::relative_positions`]
/// and [`projected_window_frame`] — are already pure; this only supplies their
/// inputs from a snapshot instead of the `World`.
#[instrument(level = Level::TRACE, skip_all, fields(?focus, ?mode, version))]
#[allow(
    clippy::too_many_arguments,
    reason = "the render inputs are independent by design; grouping them would hide the seam"
)]
pub(crate) fn render_desktop_layout(
    strip: &LayoutStrip,
    focus: Option<Entity>,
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
    for (entity, rect) in strip.relative_positions(viewport_size.y, &get_window_frame) {
        let Some(item_rect) = (if center_narrow_items {
            centered_item_frame(strip, entity, rect, windows)
        } else {
            Some(rect)
        }) else {
            continue;
        };
        let Some(window) = windows.get(&entity) else {
            continue;
        };
        let Some(size) = checked_frame_size(item_rect) else {
            continue;
        };
        // Keep logical positions untouched: parking only replaces the physical
        // projection, using the same sliver geometry as strip overflow.
        let mut strip_position = offset;
        let mut layout_origin = Origin::new(item_rect.min.x, item_rect.min.y);
        let mut projection_swiping = swiping;
        if let Some(side) = window.parking {
            strip_position.x = 0;
            projection_swiping = false;
            let Some(x) = (match side {
                ParkingSide::Left => viewport.min.x.checked_sub(size.x),
                ParkingSide::Right => Some(viewport.max.x),
            }) else {
                continue;
            };
            layout_origin.x = x;
        }
        let context = StripWindowContext {
            strip_position,
            swiping: projection_swiping,
            stacked: stacked.contains(&entity),
        };
        let Some(frame) = projected_window_frame(
            layout_origin,
            size,
            context,
            viewport,
            window.horizontal_padding,
            config,
        ) else {
            continue;
        };
        layout.frames.insert(entity, frame);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::layout::WidthIntent;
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
                        horizontal_padding: 0,
                        horizontal_cap: *horizontal_cap,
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
            strip,
            None,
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
            &strip,
            Some(entities[0]),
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
            &strip,
            None,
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
            &strip,
            None,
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
            &strip,
            None,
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
            &strip,
            None,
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
            &strip,
            None,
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
    fn a_tab_item_merges_all_member_caps_and_uses_one_geometry() {
        let mut world = World::new();
        let first = world.spawn_empty().id();
        let second = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::Tabs(vec![first, second]));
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
        assert_eq!(layout.get(second), layout.get(first));
    }

    #[test]
    fn one_unbounded_tab_member_keeps_the_whole_item_at_full_width() {
        let mut world = World::new();
        let bounded = world.spawn_empty().id();
        let unbounded = world.spawn_empty().id();
        let mut strip = LayoutStrip::default();
        strip.append_column(Column::Tabs(vec![bounded, unbounded]));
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
        assert_eq!(layout.get(bounded), Some(IRect::new(0, 0, 900, 768)));
        assert_eq!(layout.get(unbounded), layout.get(bounded));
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
}
