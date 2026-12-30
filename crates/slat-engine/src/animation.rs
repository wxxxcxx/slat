//! Pure animation math shared by the engine timeline and the layout
//! presentation bridge: easing and per-axis frame interpolation.
//!
//! No clock is read here; callers inject elapsed time and progress.

use slat_core::Rect;

/// The default easing curve: fast at the start, gently settling at the end
/// (the widely shared WM choice — Hyprland, komorebi, Rectangle).
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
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
