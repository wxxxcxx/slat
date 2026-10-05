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
use crate::ecs::layout::{Column, LayoutStrip, StripWindowContext, projected_window_frame};
use crate::ecs::tiled_visibility::ParkingSide;
use crate::ecs::window_frame::checked_frame_size;
use crate::manager::Origin;
use crate::position::PositionMode;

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
        let Some(window) = windows.get(&entity) else {
            continue;
        };
        let Some(size) = checked_frame_size(rect) else {
            continue;
        };
        // Keep logical positions untouched: parking only replaces the physical
        // projection, using the same sliver geometry as strip overflow.
        let mut strip_position = offset;
        let mut layout_origin = Origin::new(rect.min.x, rect.min.y);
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
        windows
            .iter()
            .map(|(entity, frame)| {
                (
                    *entity,
                    RenderWindow {
                        frame: *frame,
                        horizontal_padding: 0,
                        parking: None,
                    },
                )
            })
            .collect()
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
            &windows,
            &config,
            0,
        );
        assert_eq!(layout.len(), 1);
        assert!(layout.get(entities[1]).is_none());
    }
}
