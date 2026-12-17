//! Maximize's target geometry: the visible-frame rect, the centring a limited
//! window needs, and the one place the pass reads the limits that decide it.

use super::super::reconcile::{LayoutMemory, report_error};
use super::super::report::LayoutPassReport;
use crate::{
    DiagnosticsReporting, LogicalWindowId, Rect, Size, WindowLimits, WindowReading,
    ids::legacy_logical_to_surface,
};

/// The frame a maximized window targets: `visible_frame` inset by `ring` on
/// every side.
///
/// The ring is the strip the Underlay draws the `maximized` border in, so the
/// border stays visible below the real window (ADR-0038 §6). A ring wider than
/// half the display collapses to the smallest usable rect instead of producing
/// a negative size: the inset is clamped per axis and the origin stays centred.
pub fn maximize_target_rect(visible_frame: Rect, ring: f64) -> Rect {
    let half_width = (visible_frame.size.width / 2.0).max(0.0);
    let half_height = (visible_frame.size.height / 2.0).max(0.0);
    // `f64::max` maps a NaN ring to 0.0; a negative one is not a wider ring.
    let ring = ring.max(0.0);
    let inset_x = ring.min(half_width);
    let inset_y = ring.min(half_height);
    Rect::new(
        visible_frame.origin.x + inset_x,
        visible_frame.origin.y + inset_y,
        (visible_frame.size.width - inset_x * 2.0).max(0.0),
        (visible_frame.size.height - inset_y * 2.0).max(0.0),
    )
}

/// The frame a Maximize target occupies when its size limits cannot fill the
/// visible frame: the largest size the limits allow, centred in
/// `visible_frame`.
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
pub fn constrained_maximize_target_rect(visible_frame: Rect, limits: WindowLimits) -> Option<Rect> {
    let axis = |visible: f64, maximum: Option<f64>, known: bool| {
        if !known {
            return visible;
        }
        maximum.map_or(visible, |maximum| visible.min(maximum.max(0.0)))
    };
    let width = axis(
        visible_frame.size.width,
        limits.max_width,
        limits.max_width_known,
    );
    let height = axis(
        visible_frame.size.height,
        limits.max_height,
        limits.max_height_known,
    );
    if width >= visible_frame.size.width && height >= visible_frame.size.height {
        return None;
    }
    Some(crate::centered(Size::new(width, height), visible_frame))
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
    ring: f64,
    desktop: &dyn WindowReading,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) -> Rect {
    let full_bleed_rect = maximize_target_rect(screen_bounds, ring);
    match desktop.size_limits(legacy_logical_to_surface(target)) {
        Ok(limits) => {
            let live_frame = memory
                .window_facts(target)
                .and_then(|facts| facts.live_frame);
            memory.record_window_facts(target, limits, live_frame);
            constrained_maximize_target_rect(screen_bounds, limits).unwrap_or(full_bleed_rect)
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
