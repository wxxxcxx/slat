//! The focus ring: one transient glow around the window the user just focused.
//!
//! ADR-0038 §2 calls the Overlay transient by construction: the ring draws for
//! [`FocusRingPresentationSpec::duration_ms`] and then removes itself, so the
//! panel is back to zero visible layers once the last ring has faded. The look
//! is engine-owned: the platform maps [`BackdropColor`] to an AppKit colour and
//! draws the numbers below; it never invents a radius, an alpha or a duration.

use super::backdrop::BackdropColor;
use super::primitives::PresentationColor;
use crate::{
    FOCUS_RING_DEFAULT_DURATION_MS, FOCUS_RING_DEFAULT_GLOW_OPACITY,
    FOCUS_RING_DEFAULT_GLOW_RADIUS, FOCUS_RING_DEFAULT_OUTSET, FOCUS_RING_DEFAULT_PULSE_COUNT,
    FOCUS_RING_DEFAULT_STROKE_WIDTH, FocusRingConfig,
};

/// The stroke's colour alpha (the halo multiplies its own opacity onto this).
/// `0.9` keeps the line readable over a light window without reading as a
/// solid shape.
pub const FOCUS_RING_ALPHA: f64 = 0.9;
/// The opacity the ring enters at. The ring never fades *in*: it appears at
/// full strength and is lived down, which is what makes a per-focus-change
/// flash read as a glow instead of a switch-on (ticket 06).
pub const FOCUS_RING_PEAK_OPACITY: f64 = 1.0;
/// How far each pulse dips below [`FOCUS_RING_PEAK_OPACITY`] before returning
/// to full strength: low enough to read as a blink, high enough that the ring
/// never disappears between beats (ticket 01 of the focus-ring-config spec).
pub const FOCUS_RING_PULSE_TROUGH_OPACITY: f64 = 0.35;
/// The share of the ring's lifetime the pulses may use; the remainder is the
/// final fade. At `durationMs = 900` two pulses take 540ms and the fade 360ms.
pub const FOCUS_RING_PULSE_BAND_FRACTION: f64 = 0.6;

/// The fade's easing curve; the platform maps it to AppKit, the domain owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusRingEasing {
    /// Constant rate: a mechanical fade.
    Linear,
    /// Fast at the start, slow at the end: the ring lingers faintly, which
    /// reads as a glow rather than a switch-off.
    EaseOut,
}

/// One opacity keyframe of the ring's lifetime animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusRingKeyframe {
    /// Normalised position in the animation, `0.0..=1.0` of the total
    /// duration; the first frame is `0.0`, the last `1.0`.
    pub time: f64,
    /// The layer opacity at that position.
    pub opacity: f64,
}

/// One focus ring's whole lifetime: full strength, `pulse_count` dips and
/// returns, then the fade to transparent. Produced by the spec and applied
/// verbatim by the platform, so no opacity or timing value is invented there.
/// `easings` has one entry per segment (always `keyframes.len() - 1`): the pulse
/// ramps are constant-rate, the closing fade uses the spec's easing.
#[derive(Debug, Clone, PartialEq)]
pub struct FocusRingAnimation {
    /// The opacity keyframes, in order of increasing `time`.
    pub keyframes: Vec<FocusRingKeyframe>,
    /// The easing curve of each segment between consecutive keyframes.
    pub easings: Vec<FocusRingEasing>,
    /// The animation's total duration in Core Animation's seconds unit.
    pub duration_seconds: f64,
}

impl FocusRingAnimation {
    /// The opacity the layer rests at once the animation is over: the last
    /// keyframe's. The delegate removes the layer at the same moment, so this
    /// is only the model value that keeps a detached layer invisible.
    pub fn end_opacity(&self) -> f64 {
        self.keyframes
            .last()
            .map(|keyframe| keyframe.opacity)
            .unwrap_or(0.0)
    }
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
    /// this; the layer opacity the animation plays is
    /// [`FocusRingAnimation`]'s, not this.
    pub alpha: f64,
    /// How long the ring stays after focus lands, in milliseconds. Zero means
    /// "draw and remove in the same pass".
    pub duration_ms: u32,
    /// The outward offset from the window's frame to the ring's outer edge.
    pub outset: f64,
    /// The stroked outline's width.
    pub stroke_width: f64,
    /// The halo's blur radius.
    pub glow_radius: f64,
    /// The halo's peak opacity, on top of [`Self::alpha`].
    pub glow_opacity: f64,
    /// How many pulses precede the fade. `0` draws a plain fade.
    pub pulse_count: u32,
    /// The per-Space in-flight cap. The oldest ring is evicted past this.
    pub max_concurrent: usize,
    /// The closing fade's easing curve.
    pub easing: FocusRingEasing,
}

impl Default for FocusRingPresentationSpec {
    fn default() -> Self {
        Self {
            color: BackdropColor::Semantic(PresentationColor::Accent),
            alpha: FOCUS_RING_ALPHA,
            duration_ms: FOCUS_RING_DEFAULT_DURATION_MS,
            outset: FOCUS_RING_DEFAULT_OUTSET,
            stroke_width: FOCUS_RING_DEFAULT_STROKE_WIDTH,
            glow_radius: FOCUS_RING_DEFAULT_GLOW_RADIUS,
            glow_opacity: FOCUS_RING_DEFAULT_GLOW_OPACITY,
            pulse_count: FOCUS_RING_DEFAULT_PULSE_COUNT,
            max_concurrent: FOCUS_RING_MAX_CONCURRENT,
            easing: FocusRingEasing::EaseOut,
        }
    }
}

impl FocusRingPresentationSpec {
    /// Resolve the configured ring into a presentation spec.
    ///
    /// `None` means "draw nothing": `focusRing.enabled` is off. Every number a
    /// user can configure travels here; `alpha`, the in-flight cap and the
    /// easing curve stay built-in so the ring cannot become a full-screen flash.
    pub fn from_config(config: &FocusRingConfig) -> Option<Self> {
        config.enabled.then(|| Self {
            color: config.color,
            duration_ms: config.duration_ms,
            outset: config.outset,
            stroke_width: config.stroke_width,
            glow_radius: config.glow_radius,
            glow_opacity: config.glow_opacity,
            pulse_count: config.pulse_count,
            ..Self::default()
        })
    }

    /// The lifetime animation's duration in Core Animation's seconds unit.
    pub fn duration_seconds(&self) -> f64 {
        f64::from(self.duration_ms) / 1000.0
    }

    /// The painted line's rectangle inside the ring layer's own coordinate
    /// space, for a layer of `ring_size`.
    ///
    /// The rectangle is inset by half the stroke width, so Core Animation's
    /// centred stroke puts the line's *outer* edge exactly on the ring
    /// rectangle: the stroke never widens the ring. Pure, so the domain owns
    /// the whole geometry.
    pub fn outline_rect(&self, ring_size: crate::Size) -> crate::Rect {
        let inset = self.stroke_width / 2.0;
        crate::Rect::new(
            inset,
            inset,
            (ring_size.width - self.stroke_width).max(0.0),
            (ring_size.height - self.stroke_width).max(0.0),
        )
    }

    /// The animation the platform plays: full strength at the first frame,
    /// `pulse_count` dips to [`FOCUS_RING_PULSE_TROUGH_OPACITY`] and back, then
    /// transparent. `pulse_count = 0` degenerates to a single fade.
    ///
    /// Pure, so "the ring enters at full strength" and the pulse rhythm are
    /// deterministic facts rather than Core Animation behaviour.
    pub fn animation(&self) -> FocusRingAnimation {
        let pulse_count = self.pulse_count as usize;
        let mut keyframes = Vec::with_capacity(2 * pulse_count + 2);
        let mut easings = Vec::with_capacity(2 * pulse_count + 1);
        keyframes.push(FocusRingKeyframe {
            time: 0.0,
            opacity: FOCUS_RING_PEAK_OPACITY,
        });
        for pulse in 0..pulse_count {
            let band = FOCUS_RING_PULSE_BAND_FRACTION / pulse_count as f64;
            keyframes.push(FocusRingKeyframe {
                time: band * (pulse as f64 + 0.5),
                opacity: FOCUS_RING_PULSE_TROUGH_OPACITY,
            });
            // Peak -> trough is a ramp, not a fade: constant rate.
            easings.push(FocusRingEasing::Linear);
            keyframes.push(FocusRingKeyframe {
                time: band * (pulse as f64 + 1.0),
                opacity: FOCUS_RING_PEAK_OPACITY,
            });
            easings.push(FocusRingEasing::Linear);
        }
        keyframes.push(FocusRingKeyframe {
            time: 1.0,
            opacity: 0.0,
        });
        // The closing peak -> transparent segment is the fade itself.
        easings.push(self.easing);
        FocusRingAnimation {
            keyframes,
            easings,
            duration_seconds: self.duration_seconds(),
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
    /// the outset and pulled back by half the stroke, so the painted line's
    /// *outer* edge stays concentric with the window's rounded corners.
    pub fn ring_corner_radius(&self, window_corner_radius: f64) -> f64 {
        (window_corner_radius + self.outset - self.stroke_width / 2.0).max(0.0)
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
        assert_eq!(spec.duration_ms, 900);
        assert_eq!(spec.max_concurrent, FOCUS_RING_MAX_CONCURRENT);
    }

    #[test]
    fn the_default_look_is_a_thick_ring_with_two_pulses() {
        let spec = FocusRingPresentationSpec::default();
        assert_eq!(spec.stroke_width, 3.0);
        assert_eq!(spec.outset, 3.0);
        assert_eq!(spec.glow_radius, 6.0);
        assert_eq!(spec.glow_opacity, 0.35);
        assert_eq!(spec.pulse_count, 2);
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
        assert_eq!(spec.stroke_width, FOCUS_RING_DEFAULT_STROKE_WIDTH);
        assert_eq!(spec.outset, FOCUS_RING_DEFAULT_OUTSET);
        assert_eq!(spec.glow_radius, FOCUS_RING_DEFAULT_GLOW_RADIUS);
        assert_eq!(spec.glow_opacity, FOCUS_RING_DEFAULT_GLOW_OPACITY);
        assert_eq!(spec.pulse_count, FOCUS_RING_DEFAULT_PULSE_COUNT);
    }

    #[test]
    fn enabled_config_carries_the_configured_appearance_and_rhythm() {
        let config = FocusRingConfig {
            color: BackdropColor::Rgba(1, 2, 3, 4),
            duration_ms: 120,
            stroke_width: 5.5,
            outset: 2.5,
            glow_radius: 1.5,
            glow_opacity: 0.2,
            pulse_count: 4,
            ..FocusRingConfig::default()
        };
        let spec = FocusRingPresentationSpec::from_config(&config).expect("enabled draws");
        assert_eq!(spec.color, BackdropColor::Rgba(1, 2, 3, 4));
        assert_eq!(spec.duration_ms, 120);
        assert_eq!(spec.stroke_width, 5.5);
        assert_eq!(spec.outset, 2.5);
        assert_eq!(spec.glow_radius, 1.5);
        assert_eq!(spec.glow_opacity, 0.2);
        assert_eq!(spec.pulse_count, 4);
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
        assert_eq!(
            spec.ring_corner_radius(10.0),
            11.5,
            "the painted outer arc is the window radius + 3pt outset, so the \
             inset path carries the radius minus half the 3pt stroke"
        );
    }

    #[test]
    fn the_outline_hugs_the_window_edge_without_its_stroke_widening_the_ring() {
        let spec = FocusRingPresentationSpec::default();
        let window = crate::Rect::new(100.0, 50.0, 400.0, 300.0);
        let ring = spec.ring_rect(window);
        let outline = spec.outline_rect(ring.size);
        assert_eq!(
            outline,
            crate::Rect::new(1.5, 1.5, 403.0, 303.0),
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
    fn a_thicker_stroke_tightens_the_outline_inside_the_ring_rectangle() {
        let window = crate::Rect::new(100.0, 50.0, 400.0, 300.0);
        let ring = FocusRingPresentationSpec::default().ring_rect(window).size;
        let mut previous_inset = f64::NEG_INFINITY;
        for stroke_width in [1.0, 2.0, 3.0, 6.0] {
            let spec = FocusRingPresentationSpec {
                stroke_width,
                ..FocusRingPresentationSpec::default()
            };
            let outline = spec.outline_rect(ring);
            assert_eq!(outline.origin.x, stroke_width / 2.0);
            assert_eq!(outline.size.width, ring.width - stroke_width);
            assert!(
                outline.origin.x > previous_inset,
                "a wider stroke insets the path further: {stroke_width}pt"
            );
            previous_inset = outline.origin.x;
        }
    }

    #[test]
    fn the_pulse_rhythm_is_peak_trough_peak_per_pulse_then_transparent() {
        let pulse_two = FocusRingPresentationSpec::default().animation();
        let times = pulse_two
            .keyframes
            .iter()
            .map(|keyframe| keyframe.time)
            .collect::<Vec<_>>();
        let expected_times = [0.0, 0.15, 0.3, 0.45, 0.6, 1.0];
        assert_eq!(times.len(), expected_times.len());
        for (time, expected) in times.iter().zip(expected_times) {
            assert!(
                (time - expected).abs() < 1.0e-12,
                "two pulses fill 60% of the lifetime, then the fade takes the rest: \
                     {time} != {expected}"
            );
        }
        assert_eq!(
            pulse_two
                .keyframes
                .iter()
                .map(|keyframe| keyframe.opacity)
                .collect::<Vec<_>>(),
            vec![1.0, 0.35, 1.0, 0.35, 1.0, 0.0],
            "1 -> trough -> 1 -> trough -> 1 -> 0"
        );
        assert_eq!(pulse_two.easings.len(), pulse_two.keyframes.len() - 1);
        assert_eq!(pulse_two.end_opacity(), 0.0);
        assert_eq!(pulse_two.duration_seconds, 0.9);
    }

    #[test]
    fn one_pulse_dips_once_and_zero_pulses_is_a_plain_fade() {
        let one = FocusRingPresentationSpec {
            pulse_count: 1,
            ..FocusRingPresentationSpec::default()
        }
        .animation();
        let one_pairs = one
            .keyframes
            .iter()
            .map(|keyframe| (keyframe.time, keyframe.opacity))
            .collect::<Vec<_>>();
        assert_eq!(one_pairs.len(), 4);
        for (pair, expected) in
            one_pairs
                .iter()
                .zip([(0.0, 1.0), (0.3, 0.35), (0.6, 1.0), (1.0, 0.0)])
        {
            assert!(
                (pair.0 - expected.0).abs() < 1.0e-12,
                "{pair:?} != {expected:?}"
            );
            assert_eq!(pair.1, expected.1, "{pair:?} != {expected:?}");
        }
        let none = FocusRingPresentationSpec {
            pulse_count: 0,
            ..FocusRingPresentationSpec::default()
        }
        .animation();
        assert_eq!(
            none.keyframes
                .iter()
                .map(|keyframe| (keyframe.time, keyframe.opacity))
                .collect::<Vec<_>>(),
            vec![(0.0, 1.0), (1.0, 0.0)],
            "zero pulses is the pre-ticket single fade"
        );
        assert_eq!(none.easings, vec![FocusRingEasing::EaseOut]);
        assert_eq!(none.duration_seconds, 0.9);
    }

    #[test]
    fn the_fade_enters_at_full_strength_and_ends_transparent() {
        let config = FocusRingConfig {
            duration_ms: 380,
            pulse_count: 0,
            ..FocusRingConfig::default()
        };
        let spec = FocusRingPresentationSpec::from_config(&config).expect("enabled draws");
        let animation = spec.animation();
        assert_eq!(
            animation.keyframes.first().map(|keyframe| keyframe.opacity),
            Some(1.0),
            "the first frame is full strength"
        );
        assert_eq!(
            animation.end_opacity(),
            0.0,
            "the last frame is fully transparent"
        );
        assert_eq!(animation.duration_seconds, 0.38);
        assert_eq!(animation.easings, vec![spec.easing]);
    }

    #[test]
    fn the_fade_only_segments_carry_the_configured_easing() {
        let spec = FocusRingPresentationSpec {
            pulse_count: 2,
            easing: FocusRingEasing::Linear,
            ..FocusRingPresentationSpec::default()
        };
        let animation = spec.animation();
        assert_eq!(
            animation.easings,
            vec![
                FocusRingEasing::Linear,
                FocusRingEasing::Linear,
                FocusRingEasing::Linear,
                FocusRingEasing::Linear,
                FocusRingEasing::Linear,
            ],
            "pulse ramps are constant rate and the closing fade follows the spec"
        );
        let spec = FocusRingPresentationSpec {
            pulse_count: 2,
            ..FocusRingPresentationSpec::default()
        };
        let animation = spec.animation();
        let last = animation.easings.last().copied();
        assert_eq!(last, Some(FocusRingEasing::EaseOut));
    }
}
