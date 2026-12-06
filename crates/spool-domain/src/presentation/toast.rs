//! The Toast: one transient line of large text on the Interaction Overlay.
//!
//! A Toast describes what the user just did (`3 / 4` after a Space switch).
//! It draws for [`ToastPresentationSpec::duration_ms`], fades over
//! [`ToastPresentationSpec::fade_ms`] and removes itself, so the panel is back
//! to zero visible layers once the last Toast is gone (ADR-0038 §2). It never
//! joins the input shape: a hint must not swallow a click.
//!
//! The look is engine-owned like every other presentation value: the platform
//! maps [`BackdropColor`] to an AppKit colour and the numbers below to a text
//! layer; it never invents a font size, an inset or a duration of its own.
//! [`ToastText`] is the text contract: the daemon produces it through pure
//! constructors, the platform only renders the lines.

use super::backdrop::BackdropColor;
use super::focus_ring::FocusRingEasing;
use super::primitives::PresentationColor;
use crate::{Rect, TOAST_DEFAULT_DURATION_MS, ToastConfig};

/// The fade's length. The dwell in [`ToastPresentationSpec::duration_ms`]
/// ends first, then the text fades over this window.
pub const TOAST_FADE_DURATION_MS: u32 = 300;
/// How far the text sits below the display's visible-frame top edge, in points.
pub const TOAST_TOP_INSET: f64 = 64.0;
/// The font size as a fraction of the visible frame's height, so a 4K display
/// reads the same as a 1080p one instead of shrinking into a whisper.
pub const TOAST_FONT_SIZE_RATIO: f64 = 0.04;
/// The floor for very short visible frames: proportional sizing must never
/// produce an unreadable line.
pub const TOAST_MIN_FONT_SIZE: f64 = 24.0;
/// The box's height per point of font size. Sized for the single-line case the
/// ticket ships; the secondary line (ticket 02's scenes) reuses the same box.
pub const TOAST_LINE_HEIGHT_RATIO: f64 = 1.4;
/// The text box's width as a fraction of the visible frame's width. The box is
/// centred, so there is room for a long display name without clipping.
pub const TOAST_WIDTH_RATIO: f64 = 0.4;

/// One declarative Toast request: what it looks like and how long it stays.
///
/// The daemon decides *whether* a Toast is owed and what it says; this spec
/// decides *how* it looks. The platform presenter owns nothing but the
/// enumeration → AppKit mapping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastPresentationSpec {
    /// The text colour.
    pub color: BackdropColor,
    /// How long the text stays fully opaque, in milliseconds.
    pub duration_ms: u32,
    /// How long the fade takes, in milliseconds. Zero removes the text the
    /// moment the dwell ends.
    pub fade_ms: u32,
    /// The offset from the visible frame's top edge.
    pub top_inset: f64,
    /// The font size as a fraction of the visible frame's height.
    pub font_size_ratio: f64,
    /// The floor for the proportional font size.
    pub min_font_size: f64,
    /// The text box's height per point of font size.
    pub line_height_ratio: f64,
    /// The text box's width as a fraction of the visible frame's width.
    pub width_ratio: f64,
    /// The fade's easing curve. The same enumeration the focus ring uses, so
    /// the platform never invents a timing function of its own.
    pub easing: FocusRingEasing,
}

impl Default for ToastPresentationSpec {
    fn default() -> Self {
        Self {
            color: BackdropColor::Semantic(PresentationColor::White),
            duration_ms: TOAST_DEFAULT_DURATION_MS,
            fade_ms: TOAST_FADE_DURATION_MS,
            top_inset: TOAST_TOP_INSET,
            font_size_ratio: TOAST_FONT_SIZE_RATIO,
            min_font_size: TOAST_MIN_FONT_SIZE,
            line_height_ratio: TOAST_LINE_HEIGHT_RATIO,
            width_ratio: TOAST_WIDTH_RATIO,
            easing: FocusRingEasing::EaseOut,
        }
    }
}

impl ToastPresentationSpec {
    /// Resolve the configured Toast into a presentation spec.
    ///
    /// `None` means "draw nothing": `toast.enabled` is off. The config owns
    /// only `durationMs` (and the position, which has one legal value);
    /// every geometric value stays a built-in default so a user cannot turn
    /// the Toast into a full-screen billboard.
    pub fn from_config(config: &ToastConfig) -> Option<Self> {
        config.enabled.then(|| Self {
            duration_ms: config.duration_ms,
            ..Self::default()
        })
    }

    /// The dwell in Core Animation's seconds unit.
    pub fn duration_seconds(&self) -> f64 {
        f64::from(self.duration_ms) / 1000.0
    }

    /// The fade in Core Animation's seconds unit.
    pub fn fade_seconds(&self) -> f64 {
        f64::from(self.fade_ms) / 1000.0
    }

    /// The dwell plus the fade: the layer's whole lifetime in seconds.
    pub fn lifetime_seconds(&self) -> f64 {
        self.duration_seconds() + self.fade_seconds()
    }

    /// The fraction of the animation spent holding the text fully opaque.
    /// A zero-length lifetime has nothing to hold.
    pub fn hold_fraction(&self) -> f64 {
        let lifetime = self.lifetime_seconds();
        if lifetime <= 0.0 {
            return 0.0;
        }
        (self.duration_seconds() / lifetime).clamp(0.0, 1.0)
    }

    /// The font size for one display: proportional to the visible frame's
    /// height, floored so a short frame never renders unreadable text.
    pub fn font_size(&self, visible_frame: Rect) -> f64 {
        (visible_frame.size.height * self.font_size_ratio).max(self.min_font_size)
    }

    /// The text box, in engine coordinates (global top-left).
    ///
    /// Horizontally centred on the visible frame, `top_inset` below its top
    /// edge. The box is pure geometry; the layer frame goes through the panel's
    /// own conversion funnel afterwards.
    pub fn toast_rect(&self, visible_frame: Rect) -> Rect {
        let font_size = self.font_size(visible_frame);
        let width = visible_frame.size.width * self.width_ratio;
        Rect::new(
            visible_frame.origin.x + (visible_frame.size.width - width) / 2.0,
            visible_frame.origin.y + self.top_inset,
            width,
            font_size * self.line_height_ratio,
        )
    }
}

/// The text contract: one primary line plus an optional secondary line.
///
/// The literal strings live here so the daemon never invents copy and the
/// platform never composes a sentence. Ticket 01 of the toast spec ships the
/// Space scene; the remaining five scenes add their own constructors to this
/// type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastText {
    pub primary: String,
    pub secondary: Option<String>,
}

impl ToastText {
    /// One line of text.
    pub fn new(primary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: None,
        }
    }

    /// One primary line with a secondary detail line.
    pub fn with_secondary(primary: impl Into<String>, secondary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: Some(secondary.into()),
        }
    }

    /// The Space scene: `<ordinal> / <total>` in the Known Spaces order.
    ///
    /// `None` when there is only one known Space: a `1 / 1` hint is noise, and
    /// the spec explicitly asks for no Toast in that case. An ordinal outside
    /// `1..=total` is not a fact the engine can state, so it draws nothing
    /// either.
    pub fn space(ordinal: usize, total: usize) -> Option<Self> {
        (total > 1 && ordinal >= 1 && ordinal <= total)
            .then(|| Self::new(format!("{ordinal} / {total}")))
    }

    /// The lines joined with a newline, the form one text layer renders.
    pub fn layer_string(&self) -> String {
        match &self.secondary {
            Some(secondary) => format!("{}\n{secondary}", self.primary),
            None => self.primary.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_hold_the_documented_beats() {
        let spec = ToastPresentationSpec::default();
        assert_eq!(spec.duration_ms, 800, "the dwell is 800ms");
        assert_eq!(spec.fade_ms, TOAST_FADE_DURATION_MS, "the fade is 300ms");
        assert_eq!(spec.top_inset, TOAST_TOP_INSET);
        assert_eq!(spec.font_size_ratio, TOAST_FONT_SIZE_RATIO);
        assert_eq!(spec.hold_fraction(), 800.0 / 1100.0);
    }

    #[test]
    fn a_disabled_config_draws_nothing() {
        let config = ToastConfig {
            enabled: false,
            ..ToastConfig::default()
        };
        assert_eq!(ToastPresentationSpec::from_config(&config), None);
    }

    #[test]
    fn an_enabled_config_keeps_the_configured_duration_only() {
        let config = ToastConfig {
            duration_ms: 250,
            ..ToastConfig::default()
        };
        let spec = ToastPresentationSpec::from_config(&config).expect("enabled draws");
        assert_eq!(spec.duration_ms, 250);
        assert_eq!(spec.top_inset, TOAST_TOP_INSET);
        assert_eq!(spec.font_size_ratio, TOAST_FONT_SIZE_RATIO);
    }

    #[test]
    fn the_font_grows_with_the_visible_frame_height() {
        let spec = ToastPresentationSpec::default();
        let hd = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let uhd = Rect::new(0.0, 0.0, 3008.0, 1692.0);
        assert_eq!(spec.font_size(hd), 1080.0 * 0.04);
        assert_eq!(spec.font_size(uhd), 1692.0 * 0.04);
        assert!(
            spec.font_size(uhd) > spec.font_size(hd),
            "a taller frame must read bigger, not identical"
        );
        assert_eq!(spec.font_size(Rect::new(0.0, 0.0, 640.0, 400.0)), 24.0);
    }

    #[test]
    fn the_box_is_top_centred_below_the_visible_frame_top_edge() {
        let spec = ToastPresentationSpec::default();
        let visible = Rect::new(100.0, 50.0, 1000.0, 800.0);
        let rect = spec.toast_rect(visible);
        assert_eq!(rect.origin.x, 100.0 + (1000.0 - 400.0) / 2.0);
        assert_eq!(rect.origin.y, 50.0 + TOAST_TOP_INSET);
        assert_eq!(rect.size.width, 400.0);
        assert_eq!(rect.size.height, 800.0 * 0.04 * 1.4);
    }

    #[test]
    fn the_space_scene_counts_the_known_spaces() {
        assert_eq!(
            ToastText::space(3, 4),
            Some(ToastText::new("3 / 4")),
            "the ordinal and total are the whole hint"
        );
        assert_eq!(
            ToastText::space(1, 1),
            None,
            "one Space is not worth a hint"
        );
        assert_eq!(ToastText::space(0, 4), None, "zero is not an ordinal");
        assert_eq!(ToastText::space(5, 4), None, "past the total is not a fact");
    }

    #[test]
    fn a_secondary_line_joins_below_the_primary_one() {
        let text = ToastText::with_secondary("TILING PAUSED", "Stage Manager");
        assert_eq!(text.layer_string(), "TILING PAUSED\nStage Manager");
        assert_eq!(ToastText::new("FLOATING").layer_string(), "FLOATING");
    }
}
