//! The focus ring: one transient glow around the window the user just focused.
//!
//! ADR-0038 §2 calls the Overlay transient by construction: the ring draws for
//! [`FocusRingPresentationSpec::duration_ms`] and then removes itself, so the
//! panel is back to zero visible layers once the last ring has faded. The look
//! is engine-owned like every other presentation value — the platform maps
//! [`BackdropColor`] to an AppKit colour and draws the numbers below; it never
//! invents a radius, an alpha or a duration of its own.

use super::backdrop::BackdropColor;
use super::primitives::PresentationColor;
use crate::{FOCUS_RING_DEFAULT_DURATION_MS, FocusRingConfig};

/// How far the ring sits outside the window's frame, in points. The window is
/// inset from its container by `container_padding`; the ring hugs the window's
/// real edge, not the Slot.
pub const FOCUS_RING_OUTSET: f64 = 8.0;
/// The stroked outline's width. Thin enough to read as a light, thick enough
/// to survive the accent colour's own translucency.
pub const FOCUS_RING_STROKE_WIDTH: f64 = 2.0;
/// The soft glow's blur radius: the halo that makes the ring unmistakable
/// without turning into a drop shadow.
pub const FOCUS_RING_GLOW_RADIUS: f64 = 10.0;
/// The halo's peak opacity. The stroke itself paints at
/// [`FOCUS_RING_ALPHA`]; the glow is deliberately weaker than the line.
pub const FOCUS_RING_GLOW_OPACITY: f64 = 0.55;
/// The ring's own opacity. Anything higher flickers on the first frame of the
/// fade.
pub const FOCUS_RING_ALPHA: f64 = 0.9;
/// The fade's easing curve. An enumeration, not a Core Animation timing
/// function: the platform maps it to AppKit, the domain owns the look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusRingEasing {
    /// Constant rate: a mechanical fade.
    Linear,
    /// Fast at the start, slow at the end: the ring lingers faintly, which
    /// reads as a glow rather than a switch-off.
    EaseOut,
}

/// How many rings one Space may have in flight at once (per panel). Rapid
/// focus changes are capped instead of stacking up: the oldest ring is evicted
/// so the newest focus is always the one that stays visible.
pub const FOCUS_RING_MAX_CONCURRENT: usize = 8;

/// One declarative focus ring request: what to draw, how strong, and for how
/// long.
///
/// The daemon decides *whether* a ring is owed (edge detection, managed
/// window, live frame); this spec decides *what it looks like*. The platform
/// presenter owns nothing but the enumeration → AppKit mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusRingPresentationSpec {
    /// The outline and halo colour. `accent` follows the system accent colour
    /// through AppKit's dynamic colour, so the ring tracks the user's setting.
    pub color: BackdropColor,
    /// The ring's peak opacity.
    pub alpha: f64,
    /// How long the ring stays after focus lands, in milliseconds. Zero means
    /// "draw and remove in the same pass".
    pub duration_ms: u32,
    /// The outward offset from the window's frame.
    pub outset: f64,
    /// The stroked outline's width.
    pub stroke_width: f64,
    /// The halo's blur radius.
    pub glow_radius: f64,
    /// The halo's peak opacity.
    pub glow_opacity: f64,
    /// The per-Space in-flight cap. The oldest ring is evicted past this.
    pub max_concurrent: usize,
    /// The fade's easing curve.
    pub easing: FocusRingEasing,
}

impl Default for FocusRingPresentationSpec {
    fn default() -> Self {
        Self {
            color: BackdropColor::Semantic(PresentationColor::Accent),
            alpha: FOCUS_RING_ALPHA,
            duration_ms: FOCUS_RING_DEFAULT_DURATION_MS,
            outset: FOCUS_RING_OUTSET,
            stroke_width: FOCUS_RING_STROKE_WIDTH,
            glow_radius: FOCUS_RING_GLOW_RADIUS,
            glow_opacity: FOCUS_RING_GLOW_OPACITY,
            max_concurrent: FOCUS_RING_MAX_CONCURRENT,
            easing: FocusRingEasing::EaseOut,
        }
    }
}

impl FocusRingPresentationSpec {
    /// Resolve the configured ring into a presentation spec.
    ///
    /// `None` means "draw nothing": `focusRing.enabled` is off. The config
    /// owns only `color` and `durationMs` (ticket 01); every geometric value
    /// stays a built-in default so a user cannot turn the ring into a
    /// full-screen flash.
    pub fn from_config(config: &FocusRingConfig) -> Option<Self> {
        config.enabled.then(|| Self {
            color: config.color,
            duration_ms: config.duration_ms,
            ..Self::default()
        })
    }

    /// The fade-out duration in Core Animation's seconds unit.
    pub fn duration_seconds(&self) -> f64 {
        f64::from(self.duration_ms) / 1000.0
    }

    /// The ring's rectangle for one window frame: the window expanded by the
    /// outset on every side. Pure, so the daemon's geometry and the platform's
    /// layer frame cannot disagree.
    pub fn ring_rect(&self, window_frame: crate::Rect) -> crate::Rect {
        crate::Rect::new(
            window_frame.origin.x - self.outset,
            window_frame.origin.y - self.outset,
            window_frame.size.width + self.outset * 2.0,
            window_frame.size.height + self.outset * 2.0,
        )
    }

    /// The painted path's corner radius: the window's own radius pushed out by
    /// the outset, so the ring stays concentric with the window's rounded
    /// corners instead of cutting them off.
    pub fn ring_corner_radius(&self, window_corner_radius: f64) -> f64 {
        window_corner_radius + self.outset
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::PresentationColor;

    #[test]
    fn defaults_follow_the_accent_colour_and_the_documented_duration() {
        let spec = FocusRingPresentationSpec::default();
        assert_eq!(
            spec.color,
            BackdropColor::Semantic(PresentationColor::Accent),
            "the ring must follow the system accent colour by default"
        );
        assert_eq!(spec.duration_ms, FOCUS_RING_DEFAULT_DURATION_MS);
        assert_eq!(spec.max_concurrent, FOCUS_RING_MAX_CONCURRENT);
    }

    #[test]
    fn disabled_config_resolves_to_no_ring() {
        let config = FocusRingConfig {
            enabled: false,
            ..FocusRingConfig::default()
        };
        assert_eq!(FocusRingPresentationSpec::from_config(&config), None);
    }

    #[test]
    fn enabled_config_keeps_the_configured_colour_and_duration_only() {
        let config = FocusRingConfig {
            color: BackdropColor::Rgba(1, 2, 3, 4),
            duration_ms: 120,
            ..FocusRingConfig::default()
        };
        let spec = FocusRingPresentationSpec::from_config(&config).expect("enabled draws");
        assert_eq!(spec.color, BackdropColor::Rgba(1, 2, 3, 4));
        assert_eq!(spec.duration_ms, 120);
        assert_eq!(spec.outset, FOCUS_RING_OUTSET);
        assert_eq!(spec.glow_radius, FOCUS_RING_GLOW_RADIUS);
    }

    #[test]
    fn the_ring_rect_is_the_window_expanded_by_the_outset() {
        let spec = FocusRingPresentationSpec::default();
        let window = crate::Rect::new(100.0, 50.0, 400.0, 300.0);
        assert_eq!(
            spec.ring_rect(window),
            crate::Rect::new(92.0, 42.0, 416.0, 316.0),
            "the ring is outset by 8pt on every side"
        );
        assert_eq!(spec.ring_corner_radius(10.0), 18.0);
    }
}
