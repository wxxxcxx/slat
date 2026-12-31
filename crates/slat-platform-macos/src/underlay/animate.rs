//! Tick-driven geometry/style transition state for the unified Space focus frame.
//!
//! The panel samples `ActiveFocusTransition` from `advance(now)` and writes the
//! layer directly; no Core Animation transaction or animation object is used.

use super::plan::{padded_panel_rect, union};
pub(super) use super::transition::{ActiveFocusTransition, focus_transition_duration};
use crate::presentation_specs::BackdropStyle;
use objc2::rc::Retained;
use objc2_app_kit::NSColor;
use objc2_core_graphics::CGColor;
use slat_platform_api::legacy::Rect;
use std::time::Instant;

impl ActiveFocusTransition {
    pub(super) fn from_snapshot(
        from: &FocusedSnapshot,
        to_rect: Rect,
        to_corner_radius: f64,
        started_at: Instant,
        duration: f64,
    ) -> Self {
        Self {
            from_rect: from.engine_rect,
            to_rect,
            from_style: from.style,
            from_corner_radius: from.corner_radius,
            to_corner_radius,
            started_at,
            duration,
        }
    }
}

/// Visual snapshot of the existing `Focused` layer before `apply` mutates the
/// panel frame or layer style.
pub(super) struct FocusedSnapshot {
    pub(super) engine_rect: Rect,
    pub(super) model_rect: Rect,
    pub(super) style: BackdropStyle,
    pub(super) corner_radius: f64,
    pub(super) model_corner_radius: f64,
}

impl FocusedSnapshot {
    pub(super) fn capture(
        resting_rect: Rect,
        active_transition: Option<ActiveFocusTransition>,
        now: Instant,
        style: BackdropStyle,
        corner_radius: f64,
    ) -> Self {
        let (engine_rect, live_corner_radius) = active_transition
            .and_then(|transition| transition.sample_at(now))
            .unwrap_or((resting_rect, corner_radius));
        Self {
            engine_rect,
            model_rect: resting_rect,
            style,
            corner_radius: live_corner_radius,
            model_corner_radius: corner_radius,
        }
    }

    pub(super) fn target_changed(
        &self,
        target_rect: Rect,
        target_corner_radius: f64,
        target_style: BackdropStyle,
    ) -> bool {
        self.model_rect != target_rect
            || (self.model_corner_radius - target_corner_radius).abs() > 0.01
            || self.style != target_style
    }
}

pub(super) fn transition_panel_frame(
    from_rect: Rect,
    from_style: BackdropStyle,
    target_panel: Rect,
) -> Rect {
    union(padded_panel_rect(from_rect, from_style), target_panel)
}

pub(super) fn clear_cg_color() -> Retained<CGColor> {
    NSColor::clearColor().CGColor()
}
