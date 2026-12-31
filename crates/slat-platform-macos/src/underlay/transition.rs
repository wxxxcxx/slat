//! Engine-space timing and geometry interpolation for in-flight focus frame
//! transitions. Pure Rust so mid-flight redirection never decodes a stale
//! `presentationLayer` across a panel resize and is unit-testable off-thread.

use crate::presentation_specs::{BACKDROP_FOCUSED_TRANSITION_DURATION_MS, BackdropStyle};
use slat_platform_api::legacy::Rect;
use std::time::Instant;

/// Default duration (seconds) for focus/maximize frame transitions.
pub(super) fn focus_transition_duration() -> f64 {
    BACKDROP_FOCUSED_TRANSITION_DURATION_MS as f64 / 1000.0
}

/// Engine-space geometry of an in-flight focus transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ActiveFocusTransition {
    pub(super) from_rect: Rect,
    pub(super) to_rect: Rect,
    pub(super) from_style: BackdropStyle,
    pub(super) from_corner_radius: f64,
    pub(super) to_corner_radius: f64,
    pub(super) started_at: Instant,
    pub(super) duration: f64,
}

impl ActiveFocusTransition {
    pub(super) fn sample_at(&self, now: Instant) -> Option<(Rect, f64)> {
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        self.sample_at_elapsed(elapsed)
    }

    pub(super) fn sample_at_elapsed(&self, elapsed_secs: f64) -> Option<(Rect, f64)> {
        if self.duration <= 0.0 || elapsed_secs >= self.duration {
            return None;
        }
        let t = (elapsed_secs / self.duration).clamp(0.0, 1.0);
        let p = cubic_bezier_ease_out(t);
        Some((
            lerp_rect(self.from_rect, self.to_rect, p),
            lerp(self.from_corner_radius, self.to_corner_radius, p),
        ))
    }

    pub(super) fn remaining_duration(&self, now: Instant) -> Option<f64> {
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let remaining = self.duration - elapsed;
        (remaining > 0.001).then_some(remaining)
    }
}

/// Exact evaluator for `kCAMediaTimingFunctionEaseOut` (control points
/// `(0, 0)` and `(0.58, 1.0)`).
pub(super) fn cubic_bezier_ease_out(t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..20 {
        let u = 0.5 * (lo + hi);
        let x = u * u * (1.74 - 0.74 * u);
        if x < t {
            lo = u;
        } else {
            hi = u;
        }
    }
    let u = 0.5 * (lo + hi);
    u * u * (3.0 - 2.0 * u)
}

fn lerp(a: f64, b: f64, p: f64) -> f64 {
    a + (b - a) * p
}

fn lerp_rect(a: Rect, b: Rect, p: f64) -> Rect {
    Rect::new(
        lerp(a.origin.x, b.origin.x, p),
        lerp(a.origin.y, b.origin.y, p),
        lerp(a.size.width, b.size.width, p),
        lerp(a.size.height, b.size.height, p),
    )
}
