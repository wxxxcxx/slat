//! What one Split Divider paints, as pure geometry.
//!
//! A revealed divider (调比分割线) is two shapes on the seam between two sibling
//! containers: a full-length rail line that fades out at both ends, and a
//! centred grip pill (`.scratch/split-handle-polish/spec.md` §2.1). The rail
//! is cut down to the hot-zone pixels no window covers (ADR-0045), so a
//! covered stretch simply has no strip; the pill is one layer and shows only
//! where its whole rect is reachable. Everything here is arithmetic on
//! `slat-domain` rectangles and the presentation spec, so the rules are
//! testable without AppKit; [`super::split`] only applies the results to
//! `CALayer`s.

use slat_core::SplitOrientation;
use slat_platform_api::legacy::{
    Rect, SplitDividerPresentationSpec, SplitDividerState, SplitHandlePlacement,
    divider_line_thickness, divider_pill_length, divider_rect,
};

use slat_core::PresentationColor;

/// The rail line one divider paints: the full seam length of its hot zone,
/// narrowed across the seam to the state's hairline and centred on it.
///
/// The thickness is the state's token, not the seam gap: the hot zone is
/// floored at 8pt so it stays reachable, and painting that floor would put a
/// slab over a zero-length gap.
pub(super) fn line_rect(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> Rect {
    let handle = placement.handle_rect;
    let thickness = divider_line_thickness(placement.state, spec);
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

/// The centred grip pill: `pill_thickness` across the seam and the state's
/// length along it, clamped to the hot zone's length so a short seam still
/// shows a pill that fits inside it.
pub(super) fn pill_rect(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> Rect {
    let handle = placement.handle_rect;
    let along_length = seam_length(placement);
    let length = divider_pill_length(placement.state, spec)
        .min(along_length)
        .max(0.0);
    let (along_start, across) = match placement.orientation {
        SplitOrientation::Horizontal => {
            (handle.origin.y, handle.origin.x + handle.size.width / 2.0)
        }
        SplitOrientation::Vertical => (handle.origin.x, handle.origin.y + handle.size.height / 2.0),
    };
    divider_rect(
        placement.orientation,
        along_start + (along_length - length) / 2.0,
        along_start + (along_length + length) / 2.0,
        across,
        spec.pill_thickness,
    )
}

/// The hot zone's extent along the seam.
fn seam_length(placement: &SplitHandlePlacement) -> f64 {
    match placement.orientation {
        SplitOrientation::Horizontal => placement.handle_rect.size.height,
        SplitOrientation::Vertical => placement.handle_rect.size.width,
    }
}

/// Whether the divider's pill is on screen: the whole pill must lie in the
/// reachable set, so the grip never floats over a covering window.
pub(super) fn pill_is_visible(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> bool {
    placement.state.is_visible() && pill_fits_a_reachable_run(placement, spec)
}

/// Whether one reachable run contains the whole pill rect.
fn pill_fits_a_reachable_run(
    placement: &SplitHandlePlacement,
    spec: SplitDividerPresentationSpec,
) -> bool {
    let pill = pill_rect(placement, spec);
    placement
        .visible_rects
        .iter()
        .any(|reachable| intersect(*reachable, pill) == Some(pill))
}

/// The rail strips one divider actually paints: the rail line cut down to the
/// hot-zone pixels no window covers (ADR-0045 §3).
///
/// The line is always thinner than the hot zone and centred on it, so
/// intersecting each visible hot-zone segment with the line yields one strip
/// per reachable run. A covered middle section produces no strip at all — the
/// rail is never painted over a covering window — and a divider whose visible
/// set is empty paints nothing, which is exactly the Idle rendering the spec
/// asks for.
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

/// The resolved look of one divider's rail and pill in its current state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DividerPaint {
    pub(super) rail_color: PresentationColor,
    pub(super) rail_alpha: f64,
    pub(super) glow_radius: f64,
    pub(super) glow_opacity: f64,
    pub(super) pill_fill: PresentationColor,
    pub(super) pill_border: PresentationColor,
    pub(super) pill_border_width: f64,
    /// The pill's thickness across the seam, carried through so the painter
    /// can round it into a capsule without reading the spec again.
    pub(super) pill_thickness: f64,
}

/// The paint of one divider: the colours its state asks for. An `Idle`
/// divider owns no layer (see [`painted_segments`]), so this only ever colours
/// a revealed one; Hover and Idle share the hover tokens.
pub(super) fn paint(state: SplitDividerState, spec: SplitDividerPresentationSpec) -> DividerPaint {
    let dragging = state == SplitDividerState::Dragging;
    DividerPaint {
        rail_color: if dragging {
            spec.dragging_line_color
        } else {
            spec.hover_line_color
        },
        rail_alpha: if dragging {
            spec.dragging_line_alpha
        } else {
            spec.hover_line_alpha
        },
        glow_radius: if dragging {
            spec.dragging_glow_radius
        } else {
            0.0
        },
        glow_opacity: if dragging {
            spec.dragging_glow_opacity
        } else {
            0.0
        },
        pill_fill: if dragging {
            spec.dragging_pill_fill
        } else {
            spec.hover_pill_fill
        },
        pill_border: if dragging {
            spec.dragging_pill_border
        } else {
            spec.hover_pill_border
        },
        pill_border_width: spec.pill_border_width,
        pill_thickness: spec.pill_thickness,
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
    use super::{
        DividerPaint, line_rect, paint, painted_segments, pill_is_visible, pill_rect,
        visible_segments,
    };
    use slat_core::PresentationColor;
    use slat_core::SplitOrientation;
    use slat_platform_api::legacy::{NodeId, Rect, SplitHandlePlacement};
    use slat_platform_api::legacy::{SplitDividerPresentationSpec, SplitDividerState};

    fn placement(orientation: SplitOrientation, handle: Rect) -> SplitHandlePlacement {
        SplitHandlePlacement {
            split_id: NodeId(3),
            left_child_index: 0,
            orientation,
            handle_rect: handle,
            parent_rect: Rect::new(0.0, 0.0, 1000.0, 800.0),
            available_length: 1000.0,
            state: SplitDividerState::Hover,
            seam_gap: 12.0,
            visible_rects: Vec::new(),
        }
    }

    // ---- The rail (两端渐隐导轨线) ----

    /// Hover paints a 1pt rail and Dragging a 2pt rail; the line covers the
    /// whole seam and stays centred on it.
    #[test]
    fn the_rail_is_a_hairline_centred_on_the_whole_seam() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        assert_eq!(
            line_rect(&seam, spec),
            Rect::new(499.5, 0.0, 1.0, 800.0),
            "hover paints a 1pt line"
        );
        seam.state = SplitDividerState::Dragging;
        assert_eq!(
            line_rect(&seam, spec),
            Rect::new(499.0, 0.0, 2.0, 800.0),
            "dragging paints a 2pt line"
        );
        let horizontal = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 394.0, 960.0, 12.0),
        );
        assert_eq!(
            line_rect(&horizontal, spec),
            Rect::new(20.0, 399.5, 960.0, 1.0)
        );
    }

    /// The rail ignores the seam gap: a flush seam and a wide one paint the
    /// same hairline.
    #[test]
    fn the_rail_ignores_the_seam_gap() {
        let spec = SplitDividerPresentationSpec::default();
        let flush = SplitHandlePlacement {
            seam_gap: 0.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(496.0, 0.0, 8.0, 800.0),
            )
        };
        assert_eq!(line_rect(&flush, spec), Rect::new(499.5, 0.0, 1.0, 800.0));
        let wide = SplitHandlePlacement {
            seam_gap: 40.0,
            ..placement(
                SplitOrientation::Horizontal,
                Rect::new(0.0, 0.0, 40.0, 300.0),
            )
        };
        assert_eq!(line_rect(&wide, spec), Rect::new(19.5, 0.0, 1.0, 300.0));
    }

    // ---- The pill (居中胶囊握把) ----

    /// The pill is centred on the seam: 4pt across, 36pt along while hovering
    /// and 48pt while dragging.
    #[test]
    fn the_pill_is_centred_and_stretches_while_dragging() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        assert_eq!(
            pill_rect(&seam, spec),
            Rect::new(498.0, 382.0, 4.0, 36.0),
            "hover pill: 4pt across, 36pt along"
        );
        seam.state = SplitDividerState::Dragging;
        assert_eq!(pill_rect(&seam, spec), Rect::new(498.0, 376.0, 4.0, 48.0));
        let horizontal = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 394.0, 960.0, 12.0),
        );
        assert_eq!(
            pill_rect(&horizontal, spec),
            Rect::new(482.0, 398.0, 36.0, 4.0)
        );
    }

    /// A seam shorter than the pill still shows a pill that fits inside it.
    #[test]
    fn a_short_seam_clamps_the_pill_to_its_length() {
        let spec = SplitDividerPresentationSpec::default();
        let short = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 100.0, 12.0, 20.0),
        );
        assert_eq!(pill_rect(&short, spec), Rect::new(498.0, 100.0, 4.0, 20.0));
    }

    /// The pill shows only where its whole rect is reachable: a window over
    /// the middle of the seam hides the grip while the rail keeps two strips.
    #[test]
    fn the_pill_hides_where_the_seam_centre_is_covered() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        seam.visible_rects = seam.visible_rects_against(&[Rect::new(0.0, 300.0, 1000.0, 200.0)]);
        assert!(
            !pill_is_visible(&seam, spec),
            "a covered centre hides the pill even though the rail has strips"
        );
        assert_eq!(visible_segments(&seam, spec).len(), 2);
        seam.visible_rects = vec![seam.handle_rect];
        assert!(pill_is_visible(&seam, spec));
    }

    /// An idle divider shows neither rail nor pill.
    #[test]
    fn an_idle_divider_shows_no_pill() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        seam.state = SplitDividerState::Idle;
        seam.visible_rects = vec![seam.handle_rect];
        assert!(!pill_is_visible(&seam, spec));
        assert!(painted_segments(&seam, spec).is_empty());
    }

    // ---- Cutting the paint down to the reachable pixels (ADR-0045 §3) ----

    /// The line is never painted where a window covers the seam: the covered
    /// run simply has no strip.
    #[test]
    fn a_covered_run_paints_no_line_at_all() {
        let spec = SplitDividerPresentationSpec::default();
        let mut seam = placement(
            SplitOrientation::Horizontal,
            Rect::new(494.0, 0.0, 12.0, 800.0),
        );
        seam.visible_rects = seam.visible_rects_against(&[Rect::new(480.0, 300.0, 40.0, 200.0)]);
        assert_eq!(
            visible_segments(&seam, spec),
            vec![
                Rect::new(499.5, 0.0, 1.0, 300.0),
                Rect::new(499.5, 500.0, 1.0, 300.0),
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

    /// An unstamped placement carries no reachable pixel and therefore paints
    /// nothing, even though its state may say `Hover`.
    #[test]
    fn a_placement_without_reachable_pixels_paints_nothing() {
        let spec = SplitDividerPresentationSpec::default();
        let seam = placement(
            SplitOrientation::Vertical,
            Rect::new(20.0, 394.0, 960.0, 12.0),
        );
        assert!(seam.visible_rects.is_empty());
        assert!(visible_segments(&seam, spec).is_empty());
        assert!(!pill_is_visible(&seam, spec));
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
            vec![Rect::new(499.5, 100.0, 1.0, 50.0)]
        );
    }

    // ---- The paint tokens ----

    /// Hover: a faint white rail with no glow over a dark translucent pill.
    #[test]
    fn hover_paints_a_faint_rail_and_a_dark_pill() {
        assert_eq!(
            paint(
                SplitDividerState::Hover,
                SplitDividerPresentationSpec::default()
            ),
            DividerPaint {
                rail_color: PresentationColor::White,
                rail_alpha: 0.45,
                glow_radius: 0.0,
                glow_opacity: 0.0,
                pill_fill: PresentationColor::Rgba(24, 26, 30, 184),
                pill_border: PresentationColor::Rgba(255, 255, 255, 89),
                pill_border_width: 0.5,
                pill_thickness: 4.0,
            }
        );
    }

    /// Dragging: the accent rail with a soft glow over a lit accent pill.
    #[test]
    fn dragging_paints_an_accent_rail_with_glow_and_a_lit_pill() {
        assert_eq!(
            paint(
                SplitDividerState::Dragging,
                SplitDividerPresentationSpec::default()
            ),
            DividerPaint {
                rail_color: PresentationColor::Accent,
                rail_alpha: 0.90,
                glow_radius: 4.0,
                glow_opacity: 0.45,
                pill_fill: PresentationColor::Rgba(0, 122, 255, 242),
                pill_border: PresentationColor::Rgba(255, 255, 255, 166),
                pill_border_width: 0.5,
                pill_thickness: 4.0,
            }
        );
    }
}
