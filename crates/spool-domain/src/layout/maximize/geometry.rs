//! Maximize's target geometry: the visible-frame rect, the centring a limited
//! window needs, and the one place the pass reads the limits that decide it.

use super::super::reconcile::{LayoutMemory, report_error};
use super::super::report::LayoutPassReport;
use crate::{
    DiagnosticsReporting, LayoutPadding, LogicalWindowId, Rect, Size, WindowLimits, WindowReading,
    ids::legacy_logical_to_surface,
};

/// The frame a maximized window targets: exactly the single-window tiling
/// rect of the Space — `visible_frame` inset by `space_padding` per side, then
/// by `container_padding` on every side.
///
/// The uncovered strip between this rect and `visible_frame` is the padding
/// ring the Underlay draws the `maximized` border in (ADR-0038 §6). Matching
/// the single-window tiling rect means an unconstrained maximized window and a
/// lone tiled window have identical geometry under both symmetric and
/// asymmetric `space_padding`.
pub fn maximize_target_rect(
    visible_frame: Rect,
    space_padding: LayoutPadding,
    container_padding: f64,
) -> Rect {
    let padded = space_padding.inset(visible_frame);
    inset_uniform(padded, container_padding)
}

fn inset_uniform(rect: Rect, padding: f64) -> Rect {
    let padding = padding.max(0.0);
    Rect::new(
        rect.origin.x + padding,
        rect.origin.y + padding,
        (rect.size.width - padding * 2.0).max(0.0),
        (rect.size.height - padding * 2.0).max(0.0),
    )
}

/// The band rect the Underlay draws the maximized border on: the maximized
/// target rect expanded by up to `border_width` on each side, never beyond
/// `visible_frame`.
///
/// The CALayer stroke is painted inside the layer bounds, so expanding the
/// layer by the border width puts the visible stroke directly against the
/// target window's edge, inside the padding ring. The per-side clamp keeps the
/// band from spilling outside the display when a side's padding is narrower
/// than the border.
pub fn maximized_border_rect(
    visible_frame: Rect,
    space_padding: LayoutPadding,
    container_padding: f64,
    border_width: f64,
) -> Rect {
    let target = maximize_target_rect(visible_frame, space_padding, container_padding);
    let width = border_width.max(0.0);
    let left_room = (target.origin.x - visible_frame.origin.x).max(0.0);
    let top_room = (target.origin.y - visible_frame.origin.y).max(0.0);
    let right_room =
        (visible_frame.origin.x + visible_frame.size.width - target.origin.x - target.size.width)
            .max(0.0);
    let bottom_room =
        (visible_frame.origin.y + visible_frame.size.height - target.origin.y - target.size.height)
            .max(0.0);
    let left = width.min(left_room);
    let top = width.min(top_room);
    let right = width.min(right_room);
    let bottom = width.min(bottom_room);
    Rect::new(
        target.origin.x - left,
        target.origin.y - top,
        target.size.width + left + right,
        target.size.height + top + bottom,
    )
}

/// The frame a Maximize target occupies when its size limits cannot fill the
/// padded target area: the largest size the limits allow, centred in
/// `target_area`.
///
/// An application clamps a frame it refuses and keeps the origin it was asked
/// for, which is what leaves a limited window (System Settings) pinned to the
/// top-left of a full-bleed target. Centring the largest admissible size is the
/// one frame such a window can hold without being clamped, so Monocle enters it
/// centred instead of at the top-left corner.
///
/// `None` means no limit is smaller than the visible frame: the ring-inset
/// full-bleed rect stands, which is the geometry every unconstrained window had
/// before this rule. A maximum whose snapshot is unknown constrains nothing.
pub fn constrained_maximize_target_rect(target_area: Rect, limits: WindowLimits) -> Option<Rect> {
    let axis = |visible: f64, maximum: Option<f64>, known: bool| {
        if !known {
            return visible;
        }
        maximum.map_or(visible, |maximum| visible.min(maximum.max(0.0)))
    };
    let width = axis(
        target_area.size.width,
        limits.max_width,
        limits.max_width_known,
    );
    let height = axis(
        target_area.size.height,
        limits.max_height,
        limits.max_height_known,
    );
    if width >= target_area.size.width && height >= target_area.size.height {
        return None;
    }
    Some(crate::centered(Size::new(width, height), target_area))
}

/// The frame one Maximize pass gives its target: the ring-inset visible frame,
/// or the largest size the window's limits allow centred on it.
///
/// A full-bleed write to a window that caps its own size is clamped by the
/// application, which keeps the origin it was asked for and so pins the window
/// to the top-left corner. An unreadable limit set is a missing fact, not a
/// refusal (ADR-0032): the historical full-bleed target stands and the read is
/// diagnosed in this pass's report rather than changing the geometry silently.
/// The read limits become the newest fact, so the transition policy and the
/// exit judge the centred frame against them.
pub(super) fn target_rect_for(
    target: LogicalWindowId,
    screen_bounds: Rect,
    space_padding: LayoutPadding,
    container_padding: f64,
    desktop: &dyn WindowReading,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) -> Rect {
    let full_bleed_rect = maximize_target_rect(screen_bounds, space_padding, container_padding);
    match desktop.size_limits(legacy_logical_to_surface(target)) {
        Ok(limits) => {
            let live_frame = memory
                .window_facts(target)
                .and_then(|facts| facts.live_frame);
            memory.record_window_facts(target, limits, live_frame);
            constrained_maximize_target_rect(full_bleed_rect, limits).unwrap_or(full_bleed_rect)
        }
        Err(error) => {
            report_error(
                diagnostics,
                "maximize size limits unreadable",
                target,
                error.to_string(),
                None,
                report,
            );
            full_bleed_rect
        }
    }
}
