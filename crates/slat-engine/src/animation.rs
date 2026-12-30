//! Pure animation math shared by the engine timeline and the layout
//! presentation bridge: easing and per-axis frame interpolation, plus the
//! stand-in flight curve and opacity interpolation.
//!
//! No clock is read here; callers inject elapsed time and progress.

use slat_core::Rect;

/// Cubic-bezier control points of the stand-in flight curve, formerly the
/// `CAMediaTimingFunction(0.33, 1.0, 0.68, 1.0)` passed to AppKit.
pub const STANDIN_FLIGHT_EASING_CONTROL_POINTS: [f64; 4] = [0.33, 1.0, 0.68, 1.0];

/// The default easing curve: fast at the start, gently settling at the end
/// (the widely shared WM choice — Hyprland, komorebi, Rectangle).
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The stand-in flight easing curve. A deterministic bisection solve keeps
/// identical progress inputs bit-identical across runs.
pub fn ease_standin_flight(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    let [x1, y1, x2, y2] = STANDIN_FLIGHT_EASING_CONTROL_POINTS;
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..60 {
        let mid = (low + high) / 2.0;
        if bezier_coordinate(mid, x1, x2) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    bezier_coordinate((low + high) / 2.0, y1, y2)
}

/// One axis of a cubic bezier whose endpoints are 0 and 1.
fn bezier_coordinate(u: f64, p1: f64, p2: f64) -> f64 {
    let inv = 1.0 - u;
    3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
}

/// Interpolate `from` → `to` at `t` (already eased, `0.0..=1.0`). The result
/// keeps every axis independent, so a move-only or resize-only transition
/// never nudges the axis that did not change.
pub fn interpolate_frame(from: Rect, to: Rect, t: f64) -> Rect {
    let t = t.clamp(0.0, 1.0);
    Rect::new(
        from.origin.x + (to.origin.x - from.origin.x) * t,
        from.origin.y + (to.origin.y - from.origin.y) * t,
        from.size.width + (to.size.width - from.size.width) * t,
        from.size.height + (to.size.height - from.size.height) * t,
    )
}

/// Interpolate opacity at `t` (already eased, `0.0..=1.0`), clamped to the
/// valid alpha range so a flight can never paint outside `0.0..=1.0`.
pub fn interpolate_opacity(from: f64, to: f64, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    (from + (to - from) * t).clamp(0.0, 1.0)
}
