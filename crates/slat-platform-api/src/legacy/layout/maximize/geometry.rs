//! Maximize's target geometry: the visible-frame rect, the centring a limited
//! window needs, and the one place the pass reads the limits that decide it.

use super::super::reconcile::{LayoutMemory, report_error};
use super::super::report::LayoutPassReport;
use crate::legacy::{
    DiagnosticsReporting, LogicalWindowId, Rect, Size, WindowLimits, WindowReading,
    ids::legacy_logical_to_surface,
};
use slat_core::LayoutPadding;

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
    Some(crate::legacy::centered(
        Size::new(width, height),
        target_area,
    ))
}

/// Compute the push-out slide rect for a sibling window (tiled brother or
/// ordinary floating window) as the maximized target expands from
/// `target_origin` to `max_rect` inside `screen_bounds`.
///
/// macOS clamps `NSWindow` movement against the top screen edge (menu bar), so
/// siblings are never pushed upward (`y` never decreases above `sibling_rect`):
/// - siblings to the left (including top-left) slide left;
/// - siblings to the right (including top-right) slide right;
/// - siblings below slide down (and diagonally for bottom-left / bottom-right);
/// - siblings directly above the target slide toward the nearer horizontal
///   side (left or right).
///
/// Because the push-out / pull-back flights pair motion with an opacity fade
/// (`1.0 → 0.0` on enter, `0.0 → 1.0` on exit), the sibling slides by the
/// target's edge expansion (at least `MIN_PUSH_SLIDE` pt) rather than having
/// to clear the entire screen edge first.
pub fn push_out_rect_for_sibling(
    target_origin: Rect,
    max_rect: Rect,
    screen_bounds: Rect,
    sibling_rect: Rect,
) -> Rect {
    const GAP_TOLERANCE: f64 = 32.0;
    const MIN_PUSH_SLIDE: f64 = 120.0;

    let target_left = target_origin.origin.x;
    let target_right = target_origin.origin.x + target_origin.size.width;
    let target_bottom = target_origin.origin.y + target_origin.size.height;

    let sib_left = sibling_rect.origin.x;
    let sib_right = sibling_rect.origin.x + sibling_rect.size.width;
    let sib_top = sibling_rect.origin.y;

    let mut left_of = sib_right <= target_left + GAP_TOLERANCE;
    let mut right_of = sib_left >= target_right - GAP_TOLERANCE;
    let mut below = sib_top >= target_bottom - GAP_TOLERANCE;

    // Siblings directly above the target (or overlapping floating windows) pick
    // left/right/down — never upward, which macOS clamps at the menu bar.
    if !left_of && !right_of && !below {
        let sib_cx = sib_left + sibling_rect.size.width * 0.5;
        let target_cx = target_left + target_origin.size.width * 0.5;
        let screen_cx = screen_bounds.origin.x + screen_bounds.size.width * 0.5;
        let dx = sib_cx - target_cx;
        let dy = (sib_top + sibling_rect.size.height * 0.5)
            - (target_origin.origin.y + target_origin.size.height * 0.5);
        if dy > 0.0 && dy >= dx.abs() * 1.5 {
            below = true;
        } else if dx < -f64::EPSILON || (dx.abs() <= f64::EPSILON && sib_cx < screen_cx) {
            left_of = true;
        } else {
            right_of = true;
        }
    }

    let dx_left = (max_rect.origin.x - target_left).min(-MIN_PUSH_SLIDE);
    let dx_right = ((max_rect.origin.x + max_rect.size.width) - target_right).max(MIN_PUSH_SLIDE);
    let dy_bottom =
        ((max_rect.origin.y + max_rect.size.height) - target_bottom).max(MIN_PUSH_SLIDE);

    let x = if left_of {
        sib_left + dx_left
    } else if right_of {
        sib_left + dx_right
    } else {
        sib_left
    };
    let y = if below { sib_top + dy_bottom } else { sib_top };

    Rect::new(x, y, sibling_rect.size.width, sibling_rect.size.height)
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
