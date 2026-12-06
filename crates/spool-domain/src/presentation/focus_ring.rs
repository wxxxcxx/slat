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

/// How far the ring's *outer* edge sits outside the window's frame, in points.
///
/// The line itself is drawn inside that rectangle (see
/// [`FocusRingPresentationSpec::outline_rect`]), so the painted line's inner
/// edge is `outset - stroke width` points outside the window: at 3pt the glow
/// hugs the window's real edge with a 1pt air gap instead of floating 8pt away
/// from it as a detached frame (ticket 06 of the focus-truth-monocle spec).
/// The window is inset from its container by `container_padding`; the ring
/// hugs the window, not the Slot.
pub const FOCUS_RING_OUTSET: f64 = 3.0;
/// The stroked outline's width.
pub const FOCUS_RING_STROKE_WIDTH: f64 = 2.0;
/// The soft glow's blur radius.
///
/// The halo is cast by the stroke itself, so this radius spreads *around* a 2pt
/// line rather than blurring a rectangle: the light reaches roughly 6pt further
/// out and fades on both sides of the line.
pub const FOCUS_RING_GLOW_RADIUS: f64 = 6.0;
/// The halo's peak opacity, on top of the stroke colour's alpha. The line is
/// what identifies the focus; the glow only softens its edge, so it stays well
/// under half strength.
pub const FOCUS_RING_GLOW_OPACITY: f64 = 0.35;
/// The stroke's colour alpha (the halo multiplies its own opacity onto this).
/// `0.9` keeps a 2pt line readable over a light window without reading as a
/// solid shape.
pub const FOCUS_RING_ALPHA: f64 = 0.9;
/// The opacity the ring enters at, and the layer opacities the fade plays
/// between. The ring never fades *in*: it appears at full strength and is lived
/// down, which is what makes a per-focus-change flash read as a glow instead of
/// a switch-on (ticket 06).
pub const FOCUS_RING_PEAK_OPACITY: f64 = 1.0;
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

/// One focus ring's fade: the layer opacities at its two ends, how long it
/// lasts and how it is eased. Produced by the spec, applied verbatim by the
/// platform, so no opacity value is invented platform-side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusRingFade {
    /// The layer opacity at the first frame.
    pub from_opacity: f64,
    /// The layer opacity at the end of the fade.
    pub to_opacity: f64,
    /// The fade's duration in Core Animation's seconds unit.
    pub duration_seconds: f64,
    /// The fade's easing curve.
    pub easing: FocusRingEasing,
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
    /// The outline colour's alpha. The halo multiplies its own opacity onto
    /// this; the layer opacity the fade plays is [`FocusRingFade`]'s, not this.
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
    /// The halo's peak opacity, on top of [`Self::alpha`].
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

    /// The painted line's rectangle inside the ring layer's own coordinate
    /// space, for a layer of `ring_size`.
    ///
    /// The rectangle is inset by half the stroke width, so Core Animation's
    /// centred stroke puts the line's *outer* edge exactly on the ring
    /// rectangle: the stroke can never widen the ring or push the glow onto the
    /// window. Pure, like `ring_rect`, so the domain owns the whole geometry.
    pub fn outline_rect(&self, ring_size: crate::Size) -> crate::Rect {
        let inset = self.stroke_width / 2.0;
        crate::Rect::new(
            inset,
            inset,
            (ring_size.width - self.stroke_width).max(0.0),
            (ring_size.height - self.stroke_width).max(0.0),
        )
    }

    /// The fade the platform plays: full strength at the first frame, zero at
    /// the end. Pure, so "the ring enters at full strength" is a deterministic
    /// fact rather than a Core Animation behaviour.
    pub fn fade(&self) -> FocusRingFade {
        FocusRingFade {
            from_opacity: FOCUS_RING_PEAK_OPACITY,
            to_opacity: 0.0,
            duration_seconds: self.duration_seconds(),
            easing: self.easing,
        }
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
            crate::Rect::new(97.0, 47.0, 406.0, 306.0),
            "the ring is outset by 3pt on every side"
        );
        assert_eq!(spec.ring_corner_radius(10.0), 13.0);
    }

    #[test]
    fn the_outline_hugs_the_window_edge_without_its_stroke_widening_the_ring() {
        let spec = FocusRingPresentationSpec::default();
        let window = crate::Rect::new(100.0, 50.0, 400.0, 300.0);
        let ring = spec.ring_rect(window);
        let outline = spec.outline_rect(ring.size);
        assert_eq!(
            outline,
            crate::Rect::new(1.0, 1.0, 404.0, 304.0),
            "the line's outer edge lands on the ring rectangle"
        );
        // The stroke is centred on the outline: its outer edge is the ring
        // rectangle, its inner edge is one stroke width inside it.
        let outer = crate::Rect::new(
            ring.origin.x + outline.origin.x - spec.stroke_width / 2.0,
            ring.origin.y + outline.origin.y - spec.stroke_width / 2.0,
            outline.size.width + spec.stroke_width,
            outline.size.height + spec.stroke_width,
        );
        assert_eq!(outer, ring, "the stroke must not widen the ring");
        let inner_edge_offset = spec.outset - spec.stroke_width;
        assert!(
            inner_edge_offset >= 0.0,
            "the painted line stays outside the window: {inner_edge_offset}pt"
        );
    }

    #[test]
    fn the_fade_enters_at_full_strength_and_ends_transparent() {
        let config = FocusRingConfig {
            duration_ms: 380,
            ..FocusRingConfig::default()
        };
        let spec = FocusRingPresentationSpec::from_config(&config).expect("enabled draws");
        let fade = spec.fade();
        assert_eq!(fade.from_opacity, 1.0, "the first frame is full strength");
        assert_eq!(fade.to_opacity, 0.0, "the last frame is fully transparent");
        assert_eq!(fade.duration_seconds, 0.38);
        assert_eq!(fade.easing, spec.easing);
    }
}
