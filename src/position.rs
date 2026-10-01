//! Position modes and strip-offset arithmetic.
//!
//! This module is the layer shared by configuration and ECS: it turns a
//! [`PositionMode`] plus the laid-out columns into the strip offset a Space
//! should take. It therefore depends on nothing but geometry and `serde` — no
//! `bevy::ecs`, no `Config`. See ADR 0014 for the model:
//!
//! ```text
//! render = f(layout, focus, offset, mode)
//! ```

use bevy::math::IRect;
use serde::Deserialize;

/// Where the focused window sits on its display. Replaces the `auto_center`
/// boolean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionMode {
    /// The focused window is centered on the display.
    Center,
    /// The focused window is pinned to the display's left edge.
    Left,
    /// The focused window is pinned to the display's right edge.
    Right,
    /// The focused window only has to be fully visible; whitespace is tolerated.
    #[default]
    Visible,
    /// The focused window is fully visible, wasting as little display as it can.
    Packed,
}

/// The geometry of one column that a placement computation needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSlot {
    /// The column's layout x in the strip's own coordinate space.
    pub layout_x: i32,
    /// The column's width, in points.
    pub width: i32,
}

/// Computes the offset that places `focused` where `mode` wants it.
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
    // A column whose right edge does not fit an `i32` has no placeable screen
    // extent, so every branch below is undefined for it.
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

/// The minimal move that exposes `focused`; the offset is returned unchanged
/// when the window is already fully on screen.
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
/// 2. otherwise the focused window has neighbours on both sides and is centered,
///    splitting the empty space rather than moving the window off-center.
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

    // Rule 1: no neighbour on one side — push flush against that edge. Content
    // narrower than the display keeps its empty space on the opposite side.
    if focused == 0 {
        return min_x - layout_x;
    }
    if focused + 1 == columns.len() {
        return max_x - (layout_x + width);
    }

    // Rule 2: neighbours on both sides — center the focused window.
    min_x + (viewport_width - width) / 2 - layout_x
}

/// The offset that keeps the focused window at its current screen position
/// across a layout change.
///
/// `old_focused` and `new_focused` name the *same* window in the two lists: a
/// change that removes or adds a column before the focused one shifts its
/// index, so one shared index cannot address both.
///
/// Returns `None` when either column list lacks its index, or the result does
/// not fit an `i32`. The result is deliberately **not clamped**: clamping is
/// the jump continuity exists to prevent.
pub fn continuity_offset(
    old_columns: &[ColumnSlot],
    new_columns: &[ColumnSlot],
    old_focused: usize,
    new_focused: usize,
    current_offset: i32,
) -> Option<i32> {
    let old = *old_columns.get(old_focused)?;
    let new = *new_columns.get(new_focused)?;
    let delta = i64::from(old.layout_x) - i64::from(new.layout_x);
    i32::try_from(i64::from(current_offset) + delta).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(layout_x: i32, width: i32) -> ColumnSlot {
        ColumnSlot { layout_x, width }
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
    fn center_places_focused_column_in_the_middle() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Center, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(256));
    }

    #[test]
    fn center_offsets_by_the_focused_column_layout_x() {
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
    fn left_pins_the_focused_column_to_the_viewport_left() {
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
    fn right_pins_the_focused_column_to_the_viewport_right() {
        let columns = [slot(0, 512)];
        let offset = placement_offset(PositionMode::Right, &columns, 0, viewport(1024), 0);
        assert_eq!(offset, Some(512));
    }

    #[test]
    fn right_offsets_by_the_focused_column_layout_x() {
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
    fn visible_keeps_the_current_offset_when_focused_is_fully_on_screen() {
        let columns = [slot(0, 512), slot(512, 512)];
        let offset = placement_offset(PositionMode::Visible, &columns, 1, viewport(1024), 0);
        assert_eq!(offset, Some(0));
    }

    #[test]
    fn visible_returns_every_legal_offset_unchanged() {
        let columns = [slot(0, 512), slot(512, 512)];
        // Each of these leaves the focused column (screen 512..1024) inside the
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
    fn packed_centers_a_focused_window_with_neighbours_on_both_sides() {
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
    fn packed_centers_a_focused_window_when_content_is_narrower() {
        // Three 300-wide columns = 900 < 1024, focusing the middle one. The
        // focused window is centered, so the 124 points of empty space split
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

    // --- Continuity -------------------------------------------------------

    #[test]
    fn continuity_keeps_the_focused_screen_position_when_the_left_column_closes() {
        // Two 512-wide columns fill the 1024 display. Closing the left one
        // leaves the survivor at layout x 0 — index 1 in the old list, index 0
        // in the new one. Continuity must add 512 so it stays where the user
        // last saw it.
        let old = [slot(0, 512), slot(512, 512)];
        let new = [slot(0, 512)];
        let offset = continuity_offset(&old, &new, 1, 0, 0);
        assert_eq!(offset, Some(512));
        let old_screen = old[1].layout_x;
        let new_screen = new[0].layout_x + offset.unwrap();
        assert_eq!(old_screen, new_screen);
    }

    #[test]
    fn continuity_is_the_identity_when_nothing_moved() {
        let columns = [slot(0, 512), slot(512, 512)];
        assert_eq!(continuity_offset(&columns, &columns, 0, 0, -37), Some(-37));
    }

    #[test]
    fn continuity_applies_the_layout_delta() {
        let old = [slot(0, 512), slot(512, 512)];
        let new = [slot(0, 600), slot(600, 512)];
        assert_eq!(continuity_offset(&old, &new, 1, 1, 100), Some(12));
    }

    #[test]
    fn continuity_does_not_clamp_the_result() {
        let old = [slot(0, 512), slot(512, 512)];
        let new = [slot(0, 512), slot(1024, 512)];
        // The delta pushes the offset far past the viewport; that is intended.
        assert_eq!(continuity_offset(&old, &new, 1, 1, 0), Some(-512));
    }

    #[test]
    fn continuity_rejects_an_out_of_bounds_focus_on_either_list() {
        let old = [slot(0, 512), slot(512, 512)];
        let new = [slot(0, 512)];
        assert_eq!(continuity_offset(&old, &new, 5, 0, 0), None);
        assert_eq!(continuity_offset(&old, &new, 0, 5, 0), None);
        assert_eq!(continuity_offset(&old, &new, 0, 1, 0), None);
    }

    #[test]
    fn continuity_returns_none_when_the_result_overflows_i32() {
        let old = [slot(0, 512)];
        let new = [slot(-1, 512)];
        assert_eq!(continuity_offset(&old, &new, 0, 0, i32::MAX), None);
    }
}
