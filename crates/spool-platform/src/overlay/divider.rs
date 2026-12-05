//! What one Split Divider paints, as pure geometry.
//!
//! The Overlay draws the Split Divider (调比分割线) as a full-seam line, not as
//! the historical centred 32pt pill: the line spans the whole hot zone along the
//! seam and is narrowed across it to `min(gap.max(4), 8)` (ADR-0045,
//! `.scratch/split-divider/spec.md`). Everything here is arithmetic on
//! `spool-domain` rectangles and the presentation spec, so the rules are
//! testable without AppKit; [`super::split`] only applies the results to
//! `CALayer`s.

use spool_domain::{
    Rect, SplitDividerPresentationSpec, SplitDividerState, SplitHandlePlacement, SplitOrientation,
    divider_line_thickness, divider_rect,
};

/// The painted line thickness for one divider.
///
/// The clamp takes the raw seam gap (`placement.seam_gap`), never the hot
/// zone's short side: the hot zone is floored at 8pt so it stays reachable, and
/// clamping that floor would paint the 8pt cap over a zero-length gap — the spec
/// asks for `min(gap.max(4), 8)`, i.e. 4pt when the windows meet.
pub(super) fn line_thickness(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> f64 {
    divider_line_thickness(placement.seam_gap, spec)
}

/// The line one divider paints: the full seam length of its hot zone, narrowed
/// across the seam and centred on it.
pub(super) fn line_rect(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> Rect {
    let handle = placement.handle_rect;
    let thickness = line_thickness(placement, spec);
    match placement.orientation {
        SplitOrientation::Horizontal => divider_rect(
            SplitOrientation::Horizontal,
            handle.origin.y,
            handle.origin.y + handle.size.height,
            handle.origin.x + handle.size.width / 2.0,
            thickness,
        ),
        SplitOrientation::Vertical => divider_rect(
            SplitOrientation::Vertical,
            handle.origin.x,
            handle.origin.x + handle.size.width,
            handle.origin.y + handle.size.height / 2.0,
            thickness,
        ),
    }
}

/// The paint of one divider: the alpha its state asks for, and whether the
/// strip shows at all.
///
/// An `Idle` divider owns no strip (see [`painted_segments`]), so this only
/// ever colours a revealed one; `visible` stays in the result because a state
/// that paints no pixel must not be able to keep a fully transparent layer
/// around either.
pub(super) fn paint(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> DividerPaint {
    DividerPaint {
        alpha: state.alpha(spec),
        visible: state.is_visible(),
    }
}

/// The resolved look of one divider layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DividerPaint {
    pub(super) alpha: f64,
    pub(super) visible: bool,
}

/// The segments one divider actually paints: the painted line cut down to the
/// hot-zone pixels no window covers (ADR-0045 §3).
///
/// The line is always thinner than the hot zone and centred on it, so
/// intersecting each visible hot-zone segment with the line yields one straight
/// strip per reachable run. A covered middle section produces no strip at all —
/// the divider is never painted over a covering window — and a divider whose
/// visible set is empty paints nothing, which is exactly the Idle rendering the
/// spec asks for.
///
/// Segments are expressed in engine space; the caller converts them to layer
/// frames through the ordinary geometry funnel.
pub(super) fn visible_segments(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> Vec<Rect> {
    let line = line_rect(placement, spec);
    placement
        .visible_rects
        .iter()
        .filter_map(|reachable| intersect(*reachable, line))
        .filter(|segment| segment.size.width > 0.0 && segment.size.height > 0.0)
        .collect()
}

/// The strips one divider actually owns: a revealed divider paints its
/// reachable runs, and an `Idle` one owns nothing at all.
///
/// ADR-0045 §4 makes the `Idle` case structural rather than a matter of
/// opacity: the layer is not created, so "the resting Overlay carries no
/// divider pixel" is checkable by counting layers instead of by trusting an
/// alpha value. A divider that goes idle therefore drops every strip and grows
/// them back when the pointer reveals it again.
pub(super) fn painted_segments(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> Vec<Rect> {
    if placement.state.is_visible() {
        visible_segments(placement, spec)
    } else {
        Vec::new()
    }
}

/// The overlap of two engine-space rectangles, or `None` when they do not
/// overlap. Half-open on every edge, matching [`Rect::intersects`]: two rects
/// that only share an edge produce no segment.
fn intersect(left: Rect, right: Rect) -> Option<Rect> {
    let x = left.origin.x.max(right.origin.x);
    let y = left.origin.y.max(right.origin.y);
    let right_edge = (left.origin.x + left.size.width).min(right.origin.x + right.size.width);
    let bottom_edge = (left.origin.y + left.size.height).min(right.origin.y + right.size.height);
    if right_edge <= x || bottom_edge <= y {
        return None;
    }
    Some(Rect::new(x, y, right_edge - x, bottom_edge - y))
}

#[cfg(test)]
mod tests {
    use super::{DividerPaint, line_rect, line_thickness, painted_segments, visible_segments};
    use spool_domain::{NodeId, Rect, SplitDividerPresentationSpec, SplitOrientation};
    use spool_domain::{SplitDividerState, SplitHandlePlacement};

    fn placement(orientation: SplitOrientation, handle: Rect) -> SplitHandlePlacement {
        SplitHandlePlacement {
            split_id: NodeId(3),
            left_child_index: 0,
            orientation,
            handle_rect: handle,
            parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
            available_length: 1000.0,
            state: SplitDividerState::Idle,
            seam_gap: 12.0,
            visible_rects: Vec::new(),
        }
    }

    /// Ticket 02: the layer covers the whole seam. A vertical seam keeps the
    /// full 800pt height of its hot zone and paints only the 8pt line.
    #[test]
    fn a_vertical_seam_paints_the_whole_height_and_only_the_line_width() {
        let spec = SplitDividerPresentationSpec::default();
        let seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        assert_eq!(line_thickness(&seam, spec), 8.0);
        assert_eq!(line_rect(&seam, spec), Rect::new(496.0, 0.0, 8.0, 800.0));
    }

    /// The horizontal mirror: full 960pt width, 8pt tall.
    #[test]
    fn a_horizontal_seam_paints_the_whole_width_and_only_the_line_height() {
        let spec = SplitDividerPresentationSpec::default();
        let seam = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 396.0, 960.0, 12.0),
        );
        assert_eq!(line_rect(&seam, spec), Rect::new(20.0, 398.0, 960.0, 8.0));
    }

    /// The line is never thinner than the spec's 4pt floor nor wider than its
    /// 8pt cap, and it stays centred on the seam either way. A wide gap does
    /// not thicken the line into a slab.
    #[test]
    fn the_line_is_clamped_to_the_spec_floor_and_cap() {
        let spec = SplitDividerPresentationSpec::default();
        let tight = SplitHandlePlacement {
            seam_gap: 2.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(10.0, 0.0, 8.0, 300.0),
            )
        };
        assert_eq!(line_thickness(&tight, spec), 4.0);
        assert_eq!(line_rect(&tight, spec), Rect::new(12.0, 0.0, 4.0, 300.0));
        let wide = SplitHandlePlacement {
            seam_gap: 40.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(0.0, 0.0, 40.0, 300.0),
            )
        };
        assert_eq!(line_thickness(&wide, spec), 8.0);
        assert_eq!(line_rect(&wide, spec), Rect::new(16.0, 0.0, 8.0, 300.0));
    }

    /// A zero window gap keeps the hot zone at its 8pt floor — the seam must
    /// stay reachable — but the painted line still clamps the *raw* gap, so it
    /// stays 4pt instead of covering each window by 4pt.
    #[test]
    fn a_narrow_gap_paints_the_floor_while_the_hot_zone_stays_eight_points() {
        let spec = SplitDividerPresentationSpec::default();
        let flush = SplitHandlePlacement {
            seam_gap: 0.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(496.0, 0.0, 8.0, 800.0),
            )
        };
        assert_eq!(
            flush.handle_rect.size.width, 8.0,
            "hot zone keeps its floor"
        );
        assert_eq!(line_thickness(&flush, spec), 4.0, "line clamps the raw gap");
        assert_eq!(line_rect(&flush, spec), Rect::new(498.0, 0.0, 4.0, 800.0));
        // A 4pt gap is still under the floor, so it paints 4pt too.
        let narrow = SplitHandlePlacement {
            seam_gap: 4.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(496.0, 0.0, 8.0, 800.0),
            )
        };
        assert_eq!(line_thickness(&narrow, spec), 4.0);
        // The default 12pt Container Padding reaches the 8pt cap.
        let padded = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        assert_eq!(line_thickness(&padded, spec), 8.0);
    }

    /// Idle paints alpha 0 but stays resident; Hover and Dragging paint their
    /// own alpha. This is the tri-state contract the daemon's verdict feeds.
    #[test]
    fn the_three_states_paint_their_own_alpha_and_only_idle_hides() {
        let spec = SplitDividerPresentationSpec::default();
        // Idle keeps no layer at all (ADR-0045 §4): the zero alpha and the
        // "not visible" flag are the two halves of that one rule, not a
        // resident transparent layer.
        assert_eq!(
            super::paint(SplitDividerState::Idle, spec),
            DividerPaint {
                alpha: 0.0,
                visible: false
            }
        );
        assert_eq!(
            super::paint(SplitDividerState::Hover, spec),
            DividerPaint {
                alpha: 0.6,
                visible: true
            }
        );
        assert_eq!(
            super::paint(SplitDividerState::Dragging, spec),
            DividerPaint {
                alpha: 0.9,
                visible: true
            }
        );
    }

    /// The state changes the paint, never the geometry.
    #[test]
    fn the_state_never_moves_or_resizes_the_line() {
        let spec = SplitDividerPresentationSpec::default();
        let handle = Rect::new(494.0, 0.0, 12.0, 800.0);
        let mut placement = placement(SplitOrientation::Horizontal, handle);
        let idle = line_rect(&placement, spec);
        for state in [
            SplitDividerState::Hover,
            SplitDividerState::Dragging,
            SplitDividerState::Idle,
        ] {
            placement.state = state;
            assert_eq!(line_rect(&placement, spec), idle, "{state:?}");
        }
    }

    // ---- Painting is cut down to the reachable pixels (ADR-0045 §3). ----

    /// The line is never painted where a window covers the seam: the covered
    /// run simply has no strip.
    /// ADR-0045 §4: the `Idle` state owns no strip. This is the assertion the
    /// panel's `painted == 0` fact depends on, so it is stated at the geometry
    /// level where it cannot be masked by layer opacity.
    #[test]
    fn an_idle_divider_owns_no_strip_even_with_reachable_pixels() {
        let mut idle = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 25.0, 12.0, 750.0),
        );
        idle.visible_rects = vec![Rect::new(494.0, 25.0, 12.0, 750.0)];
        assert_eq!(idle.state, SplitDividerState::Idle);
        assert_eq!(
            visible_segments(&idle, SplitDividerPresentationSpec::default()).len(),
            1,
            "the reachable run itself is geometry, not state"
        );
        assert!(
            painted_segments(&idle, SplitDividerPresentationSpec::default()).is_empty(),
            "an idle divider must own no strip, or it would insulate a click"
        );

        idle.state = SplitDividerState::Hover;
        assert_eq!(
            painted_segments(&idle, SplitDividerPresentationSpec::default()).len(),
            1,
            "revealing the same geometry grows exactly one strip back"
        );
    }

    #[test]
    fn a_covered_run_paints_no_line_at_all() {
        let spec = SplitDividerPresentationSpec::default();
        // Vertical seam at x = 500, hot zone 12pt wide, 800pt tall.
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        // A floating window covers y 300..500 of the seam.
        seam.visible_rects = seam.visible_rects_against(&[Rect::new(480.0, 300.0, 40.0, 200.0)]);
        assert_eq!(
            visible_segments(&seam, spec),
            vec![
                Rect::new(496.0, 0.0, 8.0, 300.0),
                Rect::new(496.0, 500.0, 8.0, 300.0),
            ],
            "the covered middle produces no strip, so the line is never drawn \
             over the covering window"
        );
    }

    /// A fully covered seam paints nothing: the Idle rendering and "behind a
    /// window" must look identical.
    #[test]
    fn a_fully_covered_seam_paints_no_strip() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        seam.visible_rects = seam.visible_rects_against(&[Rect::new(0.0, 0.0, 1000.0, 800.0)]);
        assert!(seam.visible_rects.is_empty());
        assert!(visible_segments(&seam, spec).is_empty());
    }

    /// An unstamped placement (geometry production, or another Space) carries
    /// no reachable pixel and therefore paints nothing, even though its state
    /// may say `Hover`.
    #[test]
    fn a_placement_without_reachable_pixels_paints_nothing() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 396.0, 960.0, 12.0),
        );
        seam.state = SplitDividerState::Hover;
        assert!(seam.visible_rects.is_empty());
        assert!(visible_segments(&seam, spec).is_empty());
    }

    /// The strips stay inside the painted line, never the whole hot zone: a
    /// reachable hot-zone pixel outside the line must not widen the paint.
    #[test]
    fn a_strip_is_the_line_intersected_with_the_reachable_run() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        seam.visible_rects = vec![Rect::new(494.0, 100.0, 12.0, 50.0)];
        assert_eq!(
            visible_segments(&seam, spec),
            vec![Rect::new(496.0, 100.0, 8.0, 50.0)]
        );
    }

    /// Two dividers keep their own boundaries: the geometry is per placement,
    /// so a Space with two seams paints two distinct lines.
    #[test]
    fn two_placements_paint_two_distinct_lines() {
        let spec = SplitDividerPresentationSpec::default();
        let first = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        let mut second = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 396.0, 960.0, 12.0),
        );
        second.split_id = NodeId(4);
        assert_eq!(line_rect(&first, spec), Rect::new(496.0, 0.0, 8.0, 800.0));
        assert_eq!(line_rect(&second, spec), Rect::new(20.0, 398.0, 960.0, 8.0));
    }
}
