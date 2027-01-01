//! Split Divider geometry, states and hover reveal.
//!
//! A Split Divider is the resize control on the seam between two sibling
//! containers (`.scratch/split-divider/spec.md`). Unlike the historical
//! 64pt pill, the control covers the whole usable seam: its hot zone is a band
//! `max(gap, 8pt)` wide centred on the seam and as long as the shared edge.
//! The state model is Idle (fully transparent) / Hover (immediate, half
//! transparent) / Dragging (highlighted).

use crate::legacy::{Rect, SplitDividerPresentationSpec};
use slat_core::SplitOrientation;

/// The gap the divider spans between two adjacent windows, in points.
///
/// Container rects tile their parent with no gap, so the visible distance
/// between two adjacent windows is twice [`LayoutConfig::container_padding`].
pub fn seam_gap(container_padding: f64) -> f64 {
    2.0 * container_padding.max(0.0)
}

/// The hot-zone thickness across the seam: the window gap, but never thinner
/// than `floor` so a zero-padding layout still has a reachable band.
pub fn divider_thickness(gap: f64, floor: f64) -> f64 {
    gap.max(floor).max(0.0)
}

/// The painted rail line's thickness in one divider state.
///
/// The rail is a token, not a clamp of the seam gap: a 1pt hover line and a
/// 2pt dragging line read as hairlines against any padding, where the old
/// `min(gap.max(4), 8)` slab grew with the gap.
pub fn divider_line_thickness(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> f64 {
    match state {
        SplitDividerState::Idle => spec.hover_line_thickness,
        SplitDividerState::Hover => spec.hover_line_thickness,
        SplitDividerState::Dragging => spec.dragging_line_thickness,
    }
    .max(0.0)
}

/// The centred grip pill's length along the seam in one divider state.
pub fn divider_pill_length(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> f64 {
    match state {
        SplitDividerState::Idle | SplitDividerState::Hover => spec.hover_pill_length,
        SplitDividerState::Dragging => spec.dragging_pill_length,
    }
    .max(0.0)
}

/// Where a divider's rail fades out at each end, as `0.0..=1.0` fractions of
/// the painted run: opaque from here to `1.0 - RAIL_FADE_INSET`, transparent
/// at `0.0` and `1.0`.
pub const RAIL_FADE_INSET: f64 = 0.15;

/// The rail's gradient stop locations: transparent, opaque plateau, opaque
/// plateau, transparent. Shared by every run so two strips of one seam fade
/// the same way.
pub const RAIL_FADE_LOCATIONS: [f64; 4] = [0.0, RAIL_FADE_INSET, 1.0 - RAIL_FADE_INSET, 1.0];

/// The full-seam rectangle for one sibling boundary.
///
/// `along_start..along_end` is the shared edge on the seam axis (y for a
/// `Horizontal` split's vertical seam, x for a `Vertical` split's horizontal
/// seam); `across_center` is the seam's coordinate on the other axis.
pub fn divider_rect(
    orientation: SplitOrientation,
    along_start: f64,
    along_end: f64,
    across_center: f64,
    thickness: f64,
) -> Rect {
    let length = (along_end - along_start).max(0.0);
    let thickness = thickness.max(0.0);
    let near = across_center - thickness / 2.0;
    match orientation {
        SplitOrientation::Horizontal => Rect::new(near, along_start, thickness, length),
        SplitOrientation::Vertical => Rect::new(along_start, near, length, thickness),
    }
}

pub use slat_platform_api::SplitDividerState;

#[cfg(test)]
mod tests {
    use super::{
        RAIL_FADE_LOCATIONS, SplitDividerState, divider_line_thickness, divider_pill_length,
        divider_rect, divider_thickness, seam_gap,
    };
    use crate::legacy::{Rect, SplitDividerPresentationSpec};
    use slat_core::SplitOrientation;

    #[test]
    fn the_hot_zone_spans_the_whole_seam() {
        // A vertical seam at x=500 spanning y 0..800 with a 12pt band.
        assert_eq!(
            divider_rect(SplitOrientation::Horizontal, 0.0, 800.0, 500.0, 12.0),
            Rect::new(494.0, 0.0, 12.0, 800.0)
        );
        // A horizontal seam at y=400 spanning x 20..980 with an 8pt band.
        assert_eq!(
            divider_rect(SplitOrientation::Vertical, 20.0, 980.0, 400.0, 8.0),
            Rect::new(20.0, 396.0, 960.0, 8.0)
        );
    }

    #[test]
    fn a_degenerate_seam_produces_an_empty_rect() {
        let rect = divider_rect(SplitOrientation::Horizontal, 400.0, 400.0, 500.0, 12.0);
        assert_eq!(rect, Rect::new(494.0, 400.0, 12.0, 0.0));
        assert!(!rect.contains(crate::legacy::Point::new(500.0, 400.0)));
    }

    #[test]
    fn the_hot_zone_is_the_window_gap_but_never_thinner_than_the_floor() {
        let spec = SplitDividerPresentationSpec::default();
        // Default Container Padding is 6pt, so adjacent windows are 12pt apart.
        assert_eq!(seam_gap(6.0), 12.0);
        assert_eq!(
            divider_thickness(seam_gap(6.0), spec.min_hot_thickness),
            12.0
        );
        // Zero padding still leaves a reachable 8pt band.
        assert_eq!(seam_gap(0.0), 0.0);
        assert_eq!(divider_thickness(0.0, spec.min_hot_thickness), 8.0);
    }

    /// The rail is a hairline that does not grow with the window gap: Hover
    /// paints 1pt, Dragging 2pt, whatever the seam's padding.
    #[test]
    fn the_rail_is_a_hairline_in_every_state_whatever_the_gap() {
        let spec = SplitDividerPresentationSpec::default();
        assert_eq!(divider_line_thickness(SplitDividerState::Hover, spec), 1.0);
        assert_eq!(
            divider_line_thickness(SplitDividerState::Dragging, spec),
            2.0
        );
        assert_eq!(divider_line_thickness(SplitDividerState::Idle, spec), 1.0);
    }

    /// The grip pill stretches while the drag holds it and returns to its
    /// resting length otherwise.
    #[test]
    fn the_pill_stretches_only_while_dragging() {
        let spec = SplitDividerPresentationSpec::default();
        assert_eq!(divider_pill_length(SplitDividerState::Hover, spec), 36.0);
        assert_eq!(divider_pill_length(SplitDividerState::Dragging, spec), 48.0);
        assert_eq!(divider_pill_length(SplitDividerState::Idle, spec), 36.0);
    }

    /// The fade stops are symmetric and strictly increasing, as a gradient
    /// requires, with an opaque plateau across the middle 70% of the run.
    #[test]
    fn the_rail_fades_symmetrically_at_both_ends() {
        assert_eq!(RAIL_FADE_LOCATIONS, [0.0, 0.15, 0.85, 1.0]);
        assert!(RAIL_FADE_LOCATIONS.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
