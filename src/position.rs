//! Position modes and strip-offset arithmetic.
//!
//! This module is the layer shared by configuration and ECS: it turns a
//! [`PositionMode`] plus the laid-out columns into the strip offset a Space
//! should take. It therefore depends on nothing but geometry and the
//! [`PositionMode`] vocabulary the shared action types own. See ADR 0014 for
//! the model:
//!
//! ```text
//! render = f(layout, focus, offset, mode)
//! ```

use bevy::math::IRect;

/// Where the focused window sits on its display. Replaces the `auto_center`
/// boolean.
///
/// Defined with the shared action vocabulary because [`PositionMode`] is a
/// command argument there; re-exported here so the offset arithmetic reads
/// naturally.
pub use spool_shared_types::commands::PositionMode;

/// The complete horizontal geometry of one column that a placement computation
/// needs.
///
/// This is the column's occupied slot, not its window-content rectangle. A
/// Column Tabs column's slot includes the bar it reserves; a Stack column's slot
/// is exactly its content. Placement, focus reveal and the scroll range therefore
/// all measure the same rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSlot {
    /// The column slot's left edge in the strip's own coordinate space. With a
    /// left-side Column Tabs bar this is the bar's left edge; otherwise it is the
    /// content's left edge.
    pub layout_x: i32,
    /// The complete column extent in points: content width plus the Column Tabs
    /// bar width when the column reserves one, and content width alone for a
    /// Stack column. Both reveal placement and the scroll range use this value.
    pub width: i32,
}

impl ColumnSlot {
    /// One complete column slot at `layout_x` with `width` points of extent.
    #[must_use]
    pub const fn new(layout_x: i32, width: i32) -> Self {
        Self { layout_x, width }
    }
}

/// The offsets a strip may rest at, for `mode`, as `(min, max)`.
///
/// The values are offsets for the strip's own origin, in the same global
/// coordinate space [`placement_offset`] returns, so `offset + layout_x` is the
/// screen x of a column slot. Let `W` be the total column extent, `V` the
/// viewport width, and `min_x` its left edge.
///
/// The **core** range keeps the column extents covering the viewport:
///
/// * `W >= V`: `[min_x + V - W, min_x]` — the last column's right edge is flush
///   against `max_x`, or the first column's left edge against `min_x`.
/// * `W < V`: `[min_x, min_x + V - W]` — the whole, narrower strip slides inside.
///
/// Every mode except [`PositionMode::Packed`] extends each core end outward
/// toward the offset that puts the edge column flush against the far viewport
/// edge: the low end toward the last column's left edge at `min_x`
/// (`min_x + w_last - W`), the high end toward the first column's right edge at
/// `max_x` (`max_x - w_first`). `Packed` stays on the core range, so at least
/// one column is always on screen while `W >= V`.
/// [`PositionMode::Center`] moves each end halfway toward its flush end; the
/// other modes take the flush end in full.
///
/// A bound is the `min` (low) or `max` (high) of the core and flush ends, which
/// is what keeps the two from inverting: a single column wider than the viewport
/// has both flush ends inside the core, so its range is
/// `[min_x + V - w, min_x]` — the slide from "left edge visible" to "right edge
/// visible".
///
/// Computed in `i64`. A bound that does not fit an `i32` **saturates** to
/// [`i32::MIN`] or [`i32::MAX`] rather than panicking, and the result is ordered
/// so `min <= max`. With no columns the content is empty and the range is the
/// core range with no allowance.
pub fn scroll_range(mode: PositionMode, columns: &[ColumnSlot], viewport: IRect) -> (i32, i32) {
    let min_x = i64::from(viewport.min.x);
    let max_x = i64::from(viewport.max.x);
    let viewport_width = i64::from(viewport.width());
    let strip_width: i64 = columns.iter().map(|column| i64::from(column.width)).sum();

    let (core_low, core_high) = if strip_width >= viewport_width {
        (min_x + viewport_width - strip_width, min_x)
    } else {
        (min_x, min_x + viewport_width - strip_width)
    };

    // The edge column flush against the far viewport edge. With no columns the
    // allowance is empty and each end stays on its core value.
    let flush_low = columns.last().map_or(core_low, |column| {
        min_x + i64::from(column.width) - strip_width
    });
    let flush_high = columns
        .first()
        .map_or(core_high, |column| max_x - i64::from(column.width));

    let (low, high) = match mode {
        PositionMode::Packed => (core_low, core_high),
        PositionMode::Center => (
            core_low + (flush_low - core_low) / 2,
            core_high + (flush_high - core_high) / 2,
        ),
        PositionMode::Left | PositionMode::Right | PositionMode::Visible => {
            (core_low.min(flush_low), core_high.max(flush_high))
        }
    };

    let low = saturating_offset(low);
    let high = saturating_offset(high);
    if low <= high {
        (low, high)
    } else {
        (high, low)
    }
}

/// An `i64` offset as an `i32`, saturating at the type's ends.
fn saturating_offset(offset: i64) -> i32 {
    i32::try_from(offset).unwrap_or(if offset < 0 { i32::MIN } else { i32::MAX })
}

/// Computes the offset that places the focused column slot where `mode` wants
/// it. The slot is the complete column extent, so a fitting Column Tabs column
/// brings both its content and its bar into view; a Stack column's slot is its
/// content.
///
/// Returns `None` when the computation is not defined: `focused` is out of
/// bounds, the focused column has no representable screen extent, or the
/// resulting offset does not fit an `i32`. No branch saturates or clamps.
pub fn placement_offset(
    mode: PositionMode,
    columns: &[ColumnSlot],
    focused: usize,
    viewport: IRect,
    current_offset: i32,
) -> Option<i32> {
    let column = *columns.get(focused)?;
    // A column whose right slot edge does not fit an `i32` has no placeable
    // screen extent, so every branch below is undefined for it.
    i32::try_from(i64::from(column.layout_x) + i64::from(column.width)).ok()?;
    let layout_x = i64::from(column.layout_x);
    let width = i64::from(column.width);
    let min_x = i64::from(viewport.min.x);
    let max_x = i64::from(viewport.max.x);
    let viewport_width = i64::from(viewport.width());

    let offset = match mode {
        PositionMode::Center => min_x + (viewport_width - width) / 2 - layout_x,
        PositionMode::Left => min_x - layout_x,
        PositionMode::Right => max_x - width - layout_x,
        PositionMode::Visible => {
            return visible_offset(layout_x, width, min_x, max_x, current_offset);
        }
        PositionMode::Packed => pack_offset(columns, focused, column, min_x, max_x, viewport_width),
    };
    i32::try_from(offset).ok()
}

/// The minimal move that exposes the focused column slot; the offset is returned
/// unchanged when the complete slot is already on screen.
fn visible_offset(
    layout_x: i64,
    width: i64,
    min_x: i64,
    max_x: i64,
    current_offset: i32,
) -> Option<i32> {
    let screen_x = layout_x + i64::from(current_offset);
    if screen_x >= min_x && screen_x + width <= max_x {
        return Some(current_offset);
    }
    let offset = if screen_x < min_x {
        min_x - layout_x
    } else {
        max_x - width - layout_x
    };
    i32::try_from(offset).ok()
}

/// Packing, by the two rules of ADR 0014, in order:
///
/// 1. a side without a neighbour is pushed flush to that display edge — which
///    is also what gathers the empty space on the opposite side;
/// 2. otherwise the focused column slot has neighbours on both sides and is
///    centered, splitting the empty space rather than moving the slot off-center.
fn pack_offset(
    columns: &[ColumnSlot],
    focused: usize,
    column: ColumnSlot,
    min_x: i64,
    max_x: i64,
    viewport_width: i64,
) -> i64 {
    let layout_x = i64::from(column.layout_x);
    let width = i64::from(column.width);

    // Rule 1: no neighbour on one side — push flush against that edge. A column
    // extent narrower than the display keeps its empty space on the opposite side.
    if focused == 0 {
        return min_x - layout_x;
    }
    if focused + 1 == columns.len() {
        return max_x - (layout_x + width);
    }

    // Rule 2: neighbours on both sides — center the focused column slot.
    min_x + (viewport_width - width) / 2 - layout_x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(layout_x: i32, width: i32) -> ColumnSlot {
        ColumnSlot::new(layout_x, width)
    }

    fn viewport(width: i32) -> IRect {
        IRect::new(0, 0, width, 768)
    }

    #[test]
    fn default_mode_is_visible() {
        assert_eq!(PositionMode::default(), PositionMode::Visible);
    }

    /// The configuration accepts these exact strings; a user's init.lua names
    /// one of them, so a rename here silently changes their behaviour to the
    /// default or refuses the config outright.
    #[test]
    fn every_mode_round_trips_through_its_configuration_name() {
        for (name, mode) in [
            ("\"center\"", PositionMode::Center),
            ("\"left\"", PositionMode::Left),
            ("\"right\"", PositionMode::Right),
            ("\"visible\"", PositionMode::Visible),
            ("\"packed\"", PositionMode::Packed),
        ] {
            assert_eq!(
                serde_json::from_str::<PositionMode>(name).unwrap(),
                mode,
                "{name} must select {mode:?}"
            );
        }
    }

    #[test]
    fn an_unknown_mode_name_is_rejected_rather_than_silently_defaulted() {
        assert!(serde_json::from_str::<PositionMode>("\"middle\"").is_err());
    }

    // --- Center -----------------------------------------------------------

    #[test]
    fn center_places_the_focused_column_slot_in_the_middle() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Center, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(256));
    }

    #[test]
    fn center_offsets_by_the_focused_column_slot_left() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Center, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(-256));
    }

    #[test]
    fn center_respects_a_non_zero_viewport_origin() {
        let columns = [slot(0, 512)];
        let offset = placement_offset(
            PositionMode::Center,
            &columns,
            0,
            IRect::new(100, 0, 1124, 768),
            0,
        );
        assert_eq!(offset, Some(356));
    }

    #[test]
    fn center_rejects_an_out_of_bounds_focus() {
        let columns = [slot(0, 512), slot(512, 512)];
        assert_eq!(
            placement_offset(PositionMode::Center, &columns, 5, viewport(1024), 0),
            None
        );
    }

    #[test]
    fn center_rejects_a_column_outside_i32() {
        let columns = [slot(i32::MIN, 10)];
        assert_eq!(
            placement_offset(PositionMode::Center, &columns, 0, viewport(10), 0),
            None
        );
    }

    // --- Left -------------------------------------------------------------

    #[test]
    fn left_pins_the_focused_column_slot_to_the_viewport_left() {
        let columns = [slot(512, 512)];
        let offset = placement_offset(PositionMode::Left, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(-512));
    }

    #[test]
    fn left_respects_a_non_zero_viewport_origin() {
        let columns = [slot(512, 512)];
        let offset = placement_offset(
            PositionMode::Left,
            &columns,
            0,
            IRect::new(100, 0, 1124, 768),
            0,
        );
        assert_eq!(offset, Some(-412));
    }

    #[test]
    fn left_ignores_the_current_offset() {
        let columns = [slot(512, 512)];
        let offset = placement_offset(PositionMode::Left, &columns, 0, viewport(1024), 999);
        assert_eq!(offset, Some(-512));
    }

    #[test]
    fn left_rejects_an_out_of_bounds_focus() {
        assert_eq!(
            placement_offset(PositionMode::Left, &[], 0, viewport(1024), 0),
            None
        );
    }

    #[test]
    fn left_rejects_a_column_outside_i32() {
        let columns = [slot(i32::MIN, 10)];
        assert_eq!(
            placement_offset(PositionMode::Left, &columns, 0, viewport(10), 0),
            None
        );
    }

    // --- Right ------------------------------------------------------------

    #[test]
    fn right_pins_the_focused_column_slot_to_the_viewport_right() {
        let columns = [slot(0, 512)];
        let offset = placement_offset(PositionMode::Right, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(512));
    }

    #[test]
    fn right_offsets_by_the_focused_column_slot_left() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Right, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(0));
    }

    #[test]
    fn right_respects_a_non_zero_viewport_origin() {
        let columns = [slot(0, 512)];
        let offset = placement_offset(
            PositionMode::Right,
            &columns,
            0,
            IRect::new(100, 0, 1124, 768),
            0,
        );
        assert_eq!(offset, Some(612));
    }

    #[test]
    fn right_rejects_an_out_of_bounds_focus() {
        let columns = [slot(0, 512)];
        assert_eq!(
            placement_offset(PositionMode::Right, &columns, 3, viewport(1024), 0),
            None
        );
    }

    #[test]
    fn right_rejects_a_column_outside_i32() {
        let columns = [slot(i32::MIN, 10)];
        assert_eq!(
            placement_offset(PositionMode::Right, &columns, 0, viewport(10), 0),
            None
        );
    }

    // --- Visible ----------------------------------------------------------

    #[test]
    fn visible_keeps_the_current_offset_when_the_focused_slot_is_fully_on_screen() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Visible, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(0));
    }

    #[test]
    fn visible_returns_every_legal_offset_unchanged() {
        let columns = [slot(0, 512), slot(512, 512)];
        // Each of these leaves the focused slot (screen 512..1024) inside the
        // viewport, so the passed offset must come back verbatim.
        for current in [0, -512, -300, -1] {
            assert_eq!(
                placement_offset(PositionMode::Visible, &columns, 1, viewport(1024), current),
                Some(current),
                "current offset {current} should be preserved"
            );
        }
    }

    #[test]
    fn visible_scrolls_the_least_to_expose_a_right_overflow() {
        let columns = [slot(0, 512), slot(512, 512)];
        // Screen x = 512 + 100 = 612, right edge 1124 > 1024.
        let offset = placement_offset(PositionMode::Visible, &columns, 1, viewport(1024), 100);
        assert_eq!(offset, Some(0));
    }

    #[test]
    fn visible_scrolls_the_least_to_expose_a_left_overflow() {
        let columns = [slot(0, 512)];
        // Screen x = -100 < 0.
        let offset = placement_offset(PositionMode::Visible, &columns, 0, viewport(1024), -100);
        assert_eq!(offset, Some(0));
    }

    #[test]
    fn visible_rejects_an_out_of_bounds_focus() {
        let columns = [slot(0, 512)];
        assert_eq!(
            placement_offset(PositionMode::Visible, &columns, 7, viewport(1024), 0),
            None
        );
    }

    #[test]
    fn visible_rejects_an_offset_outside_i32() {
        let columns = [slot(i32::MAX, 10)];
        assert_eq!(
            placement_offset(PositionMode::Visible, &columns, 0, viewport(10), 0),
            None
        );
    }

    // --- Packed -----------------------------------------------------------

    #[test]
    fn packed_centers_a_focused_slot_with_neighbours_on_both_sides() {
        // Three 512-wide columns = 1536 > 1024, so rule 2 does not fire and the
        // focused middle column centers.
        let columns = [slot(0, 512), slot(512, 512), slot(1024, 512)];
        let offset = placement_offset(PositionMode::Packed, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(-256));
        // Symmetric overflow: the content spills equally off both edges.
        let left_spill = 256;
        let right_spill = (-256 + 1536) - 1024;
        assert_eq!(left_spill, right_spill);
    }

    #[test]
    fn packed_pushes_right_when_there_is_no_right_neighbour() {
        // Focused is the last column: its right edge lands on the display's
        // right edge and the content fills the screen with no whitespace.
        let columns = [slot(0, 512), slot(512, 512), slot(1024, 512)];
        let offset = placement_offset(PositionMode::Packed, &columns, 2, viewport(1024), 0);
        assert_eq!(offset, Some(-512));
        let content_left = -512;
        let content_right = -512 + 1536;
        assert!(
            content_left <= 0 && content_right >= 1024,
            "content fills screen"
        );
    }

    #[test]
    fn packed_pushes_left_when_there_is_no_left_neighbour() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(
            PositionMode::Packed,
            &columns,
            0,
            IRect::new(100, 0, 1124, 768),
            0,
        );
        assert_eq!(offset, Some(100));
    }

    #[test]
    fn packed_centers_a_focused_slot_when_the_strip_is_narrower() {
        // Three 300-wide columns = 900 < 1024, focusing the middle one. The
        // focused slot is centered, so the 124 points of empty space split
        // 62 to each side rather than gathering on the right.
        let columns = [slot(0, 300), slot(300, 300), slot(600, 300)];
        let offset = placement_offset(PositionMode::Packed, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(62));
        // The focused column (layout 300..600) lands at 362..662, centered.
        let focused_screen = 300 + offset.unwrap();
        assert_eq!(focused_screen + 150, 1024 / 2);
    }

    #[test]
    fn packed_gathers_empty_space_on_one_side_when_the_focused_edge_column_is_pushed() {
        // The same narrow content, focusing the rightmost column: rule 1 pushes
        // it flush to the right edge, so the 124 points of empty space sit
        // entirely to the left of the content.
        let columns = [slot(0, 300), slot(300, 300), slot(600, 300)];
        let offset = placement_offset(PositionMode::Packed, &columns, 2, viewport(1024), 0);
        assert_eq!(offset, Some(124));
        assert_eq!(
            600 + offset.unwrap() + 300,
            1024,
            "flushed to the right edge"
        );
    }

    #[test]
    fn packed_packs_a_single_narrow_column_to_the_left() {
        let columns = [slot(0, 300)];
        let offset = placement_offset(PositionMode::Packed, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(0));
    }

    /// Every position mode reads the complete slot width. These slots represent
    /// content plus a reserved Column Tabs bar; there is no separate content
    /// rectangle for placement to fall back to.
    #[test]
    fn every_mode_targets_the_complete_column_slot() {
        let columns = [ColumnSlot::new(0, 300), ColumnSlot::new(300, 500)];
        let focused = 1;

        assert_eq!(
            placement_offset(PositionMode::Center, &columns, focused, viewport(1000), 0),
            Some(-50),
            "center uses the 500-point slot, not its narrower content"
        );
        assert_eq!(
            placement_offset(PositionMode::Left, &columns, focused, viewport(1000), 0),
            Some(-300),
            "left starts the complete slot at the viewport edge"
        );
        assert_eq!(
            placement_offset(PositionMode::Right, &columns, focused, viewport(1000), 0),
            Some(200),
            "right ends the complete slot at the viewport edge"
        );
        assert_eq!(
            placement_offset(
                PositionMode::Visible,
                &columns,
                focused,
                viewport(1000),
                500
            ),
            Some(200),
            "visible closes the slot shortfall instead of the content shortfall"
        );
        assert_eq!(
            placement_offset(PositionMode::Packed, &columns, focused, viewport(1000), 0),
            Some(200),
            "packed treats the complete slot as the edge column"
        );
    }

    #[test]
    fn packed_rejects_an_out_of_bounds_focus() {
        let columns = [slot(0, 512)];
        assert_eq!(
            placement_offset(PositionMode::Packed, &columns, 4, viewport(1024), 0),
            None
        );
    }

    #[test]
    fn packed_rejects_an_empty_column_list() {
        assert_eq!(
            placement_offset(PositionMode::Packed, &[], 0, viewport(1024), 0),
            None
        );
    }

    // --- scroll_range -----------------------------------------------------

    /// The viewport the range tests use. Its origin is zero unless a test wants
    /// to prove the range is expressed in global coordinates.
    fn range_columns(widths: &[i32]) -> Vec<ColumnSlot> {
        let mut layout_x = 0;
        widths
            .iter()
            .map(|&width| {
                let column = slot(layout_x, width);
                layout_x += width;
                column
            })
            .collect()
    }

    fn at(mode: PositionMode, widths: &[i32], viewport_width: i32) -> (i32, i32) {
        scroll_range(mode, &range_columns(widths), viewport(viewport_width))
    }

    #[test]
    fn visible_extent_wider_than_the_viewport_reaches_both_flush_ends() {
        // Three 400-wide columns, W = 1200 on a 1000 viewport. Core (-200, 0);
        // flush (-800, 600). At -800 the last column renders [0, 400]; at 600
        // the first renders [600, 1000].
        for mode in [
            PositionMode::Visible,
            PositionMode::Left,
            PositionMode::Right,
        ] {
            assert_eq!(at(mode, &[400, 400, 400], 1000), (-800, 600), "{mode:?}");
        }
    }

    #[test]
    fn packed_keeps_the_core_range_so_the_extents_cover_the_viewport() {
        let (low, high) = at(PositionMode::Packed, &[400, 400, 400], 1000);
        assert_eq!((low, high), (-200, 0));
        // Both extremes still cover the viewport with column extents, so no blank
        // can appear.
        assert_eq!(low + 1200, 1000, "last right edge flush at max_x");
        assert_eq!(high, 0, "first left edge flush at min_x");
    }

    #[test]
    fn center_reaches_halfway_toward_each_flush_end() {
        // Wider: core (-200, 0), flush (-800, 600) -> (-500, 300).
        assert_eq!(
            at(PositionMode::Center, &[400, 400, 400], 1000),
            (-500, 300)
        );
        // Narrower: core (0, 400), flush (-300, 700) -> (-150, 550).
        assert_eq!(at(PositionMode::Center, &[300, 300], 1000), (-150, 550));
    }

    #[test]
    fn a_narrower_strip_slides_inside_the_viewport() {
        // W = 600 < V = 1000. Core (0, 400); flush (-300, 700).
        for mode in [
            PositionMode::Visible,
            PositionMode::Left,
            PositionMode::Right,
        ] {
            assert_eq!(at(mode, &[300, 300], 1000), (-300, 700), "{mode:?}");
        }
        assert_eq!(
            at(PositionMode::Packed, &[300, 300], 1000),
            (0, 400),
            "packed keeps the strip inside the viewport"
        );
    }

    #[test]
    fn a_last_column_wider_than_the_viewport_falls_back_to_the_core_end() {
        // [400, 1600], W = 2000, V = 1000. flush_low = 1600 - 2000 = -400 is
        // inside the core (-1000, 0), so the low end is the core end.
        assert_eq!(at(PositionMode::Visible, &[400, 1600], 1000), (-1000, 600));
    }

    #[test]
    fn a_first_column_wider_than_the_viewport_falls_back_to_the_core_end() {
        // [1600, 400], W = 2000, V = 1000. flush_high = 1000 - 1600 = -600 is
        // inside the core (-1000, 0), so the high end is the core end.
        assert_eq!(at(PositionMode::Visible, &[1600, 400], 1000), (-1600, 0));
    }

    #[test]
    fn a_single_column_wider_than_the_viewport_slides_between_its_edges() {
        // The fallback: left edge visible to right edge visible, (V - w, 0).
        for mode in [
            PositionMode::Visible,
            PositionMode::Left,
            PositionMode::Right,
        ] {
            assert_eq!(at(mode, &[1500], 1000), (-500, 0), "{mode:?}");
        }
        // Centering the same single sliding column collapses to its midpoint,
        // where the overflow is split evenly.
        assert_eq!(at(PositionMode::Center, &[1500], 1000), (-250, -250));
        assert_eq!(at(PositionMode::Packed, &[1500], 1000), (-500, 0));
    }

    #[test]
    fn total_extent_exactly_as_wide_as_the_viewport_has_a_touching_core() {
        // W == V == 1000. Core (0, 0); flush (-500, 500).
        assert_eq!(at(PositionMode::Packed, &[500, 500], 1000), (0, 0));
        assert_eq!(at(PositionMode::Visible, &[500, 500], 1000), (-500, 500));
        assert_eq!(at(PositionMode::Center, &[500, 500], 1000), (-250, 250));
    }

    #[test]
    fn the_range_is_expressed_in_global_viewport_coordinates() {
        // A viewport whose left edge is at x = 100 shifts every bound by 100.
        let viewport = IRect::new(100, 0, 1124, 768);
        let columns = range_columns(&[400, 400, 400]);
        assert_eq!(
            scroll_range(PositionMode::Visible, &columns, viewport),
            (-700, 724)
        );
    }

    #[test]
    fn a_saturated_bound_does_not_panic() {
        // A strip far wider than any i32 makes the low core bound unrepresentable.
        let columns = [slot(0, i32::MAX), slot(0, i32::MAX)];
        let (low, high) = scroll_range(PositionMode::Visible, &columns, viewport(100));
        assert_eq!(low, i32::MIN, "an unrepresentable low bound saturates");
        assert!(low <= high);
    }

    #[test]
    fn the_range_never_inverts() {
        let cases: &[(&[i32], i32)] = &[
            (&[], 1000),
            (&[10], 1000),
            (&[1500], 1000),
            (&[400, 400, 400], 1000),
            (&[300, 300], 1000),
            (&[1600, 400], 1000),
            (&[400, 1600], 1000),
            (&[500, 500], 1000),
            (&[1, 1, 1], 1000),
            (&[2000, 2000], 1000),
        ];
        for &(widths, viewport_width) in cases {
            for mode in [
                PositionMode::Center,
                PositionMode::Left,
                PositionMode::Right,
                PositionMode::Visible,
                PositionMode::Packed,
            ] {
                let (low, high) = at(mode, widths, viewport_width);
                assert!(low <= high, "{mode:?} {widths:?} gave ({low}, {high})");
            }
        }
    }
}
