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
use crate::{PauseReason, Rect, TOAST_DEFAULT_DURATION_MS, ToastConfig, WindowClass};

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

/// Every literal the Toast can say (`.scratch/toast/spec.md` scenes 2–6). The
/// copy lives here so the daemon never composes a sentence.
pub const TOAST_TILING_ON: &str = "TILING ON";
pub const TOAST_TILING_OFF: &str = "TILING OFF";
pub const TOAST_TILING_PAUSED: &str = "TILING PAUSED";
pub const TOAST_MONOCLE_ON: &str = "MONOCLE ON";
pub const TOAST_MONOCLE_OFF: &str = "MONOCLE OFF";
pub const TOAST_FLOATING: &str = "FLOATING";
pub const TOAST_TILING: &str = "TILING";
/// Decimal places for the ratio scene (`0.618`). Trailing zeros are trimmed
/// afterwards, so `0.5` reads as `0.5` and not `0.500`.
pub const TOAST_SHARE_DECIMALS: usize = 3;
/// The reason line the pause scene puts under `TILING PAUSED`.
pub const TOAST_REASON_STAGE_MANAGER: &str = "Stage Manager";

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
/// platform never composes a sentence. Every scene of the toast spec has its
/// own constructor on this type.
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

    /// The Space scene: `<ordinal> / <total>` in the owner display's own
    /// Space strip (GLOSSARY.md "Space Strip"), never a cross-display order.
    ///
    /// `None` when the strip holds one Space: a `1 / 1` hint is noise, and
    /// the spec explicitly asks for no Toast in that case. An ordinal outside
    /// `1..=total` is not a fact the engine can state, so it draws nothing
    /// either.
    pub fn space(ordinal: usize, total: usize) -> Option<Self> {
        (total > 1 && ordinal >= 1 && ordinal <= total)
            .then(|| Self::new(format!("{ordinal} / {total}")))
    }

    /// The tiling switch scene: `TILING ON` / `TILING OFF`.
    pub fn tiling(enabled: bool) -> Self {
        Self::switch(TOAST_TILING_ON, TOAST_TILING_OFF, enabled)
    }

    /// The Monocle switch scene: `MONOCLE ON` / `MONOCLE OFF`.
    ///
    /// The Maximize hotkey toggles Monocle per Space (ADR-0023 2026-12-06
    /// Amendment); this is what the press says once the mode flag really
    /// changed.
    pub fn monocle(enabled: bool) -> Self {
        Self::switch(TOAST_MONOCLE_ON, TOAST_MONOCLE_OFF, enabled)
    }

    /// The boolean-switch shape both switch scenes share: the copy a flag
    /// reads as.
    fn switch(on: &str, off: &str, enabled: bool) -> Self {
        Self::new(if enabled { on } else { off })
    }

    /// The Stage Manager pause scene: `TILING PAUSED` with the reason below
    /// it, so a user who never opened the setting still learns where the
    /// pause comes from.
    pub fn pause(reason: PauseReason) -> Self {
        Self::with_secondary(TOAST_TILING_PAUSED, pause_reason_label(reason))
    }

    /// The window layer scene: `FLOATING` / `TILING`.
    ///
    /// `None` for [`WindowClass::Ignored`]: an ignored window never joined the
    /// managed layers, so a layer name would describe a change that did not
    /// happen.
    pub fn window_layer(class: WindowClass) -> Option<Self> {
        match class {
            WindowClass::Floating => Some(Self::new(TOAST_FLOATING)),
            WindowClass::Tiled => Some(Self::new(TOAST_TILING)),
            WindowClass::Ignored => None,
        }
    }

    /// The ratio scene: the focused window's current share of its split.
    ///
    /// Rounded to [`TOAST_SHARE_DECIMALS`] and stripped of trailing zeros, so
    /// the preset cycle reads `0.5` → `0.618`. `None` for a value that is not
    /// a real share: a hint cannot state a number the split does not have.
    pub fn layout_share(share: f64) -> Option<Self> {
        if !share.is_finite() || share <= 0.0 || share >= 1.0 {
            return None;
        }
        let formatted = format!("{share:.TOAST_SHARE_DECIMALS$}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        Some(Self::new(trimmed))
    }

    /// The display scene: the target display's name.
    ///
    /// `None` when the desktop has one display (the spec suppresses the hint
    /// there: the name answers a question nobody asked) or when the display
    /// reports no name to show.
    pub fn display_name(name: &str, display_count: usize) -> Option<Self> {
        let name = name.trim();
        (display_count > 1 && !name.is_empty()).then(|| Self::new(name))
    }

    /// The lines joined with a newline, the form one text layer renders.
    pub fn layer_string(&self) -> String {
        match &self.secondary {
            Some(secondary) => format!("{}\n{secondary}", self.primary),
            None => self.primary.clone(),
        }
    }
}

/// The human label for a pause reason. The engine's `as_str` is the JSON
/// identifier (`stageManager`); this is the copy a user reads.
const fn pause_reason_label(reason: PauseReason) -> &'static str {
    match reason {
        PauseReason::StageManager => TOAST_REASON_STAGE_MANAGER,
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
    fn the_space_scene_names_the_strip_position_and_length() {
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

    #[test]
    fn the_tiling_scene_reports_which_way_the_switch_went() {
        assert_eq!(ToastText::tiling(true), ToastText::new(TOAST_TILING_ON));
        assert_eq!(ToastText::tiling(false), ToastText::new(TOAST_TILING_OFF));
    }

    #[test]
    fn the_monocle_scene_reports_which_way_the_mode_went() {
        assert_eq!(ToastText::monocle(true), ToastText::new(TOAST_MONOCLE_ON));
        assert_eq!(ToastText::monocle(false), ToastText::new(TOAST_MONOCLE_OFF));
    }

    #[test]
    fn the_pause_scene_pairs_the_headline_with_its_reason() {
        let text = ToastText::pause(crate::PauseReason::StageManager);
        assert_eq!(text.primary, TOAST_TILING_PAUSED);
        assert_eq!(text.secondary.as_deref(), Some(TOAST_REASON_STAGE_MANAGER));
    }

    #[test]
    fn the_layer_scene_names_the_layer_the_window_now_has() {
        assert_eq!(
            ToastText::window_layer(crate::WindowClass::Floating),
            Some(ToastText::new(TOAST_FLOATING))
        );
        assert_eq!(
            ToastText::window_layer(crate::WindowClass::Tiled),
            Some(ToastText::new(TOAST_TILING))
        );
        assert_eq!(
            ToastText::window_layer(crate::WindowClass::Ignored),
            None,
            "an ignored window never changed layer"
        );
    }

    #[test]
    fn the_ratio_scene_formats_the_share_without_trailing_zeros() {
        assert_eq!(
            ToastText::layout_share(0.618),
            Some(ToastText::new("0.618")),
            "the preset is the whole hint"
        );
        assert_eq!(ToastText::layout_share(0.5), Some(ToastText::new("0.5")));
        assert_eq!(
            ToastText::layout_share(1.0 / 3.0),
            Some(ToastText::new("0.333")),
            "a repeating preset rounds instead of printing its tail"
        );
        assert_eq!(ToastText::layout_share(0.2), Some(ToastText::new("0.2")));
    }

    #[test]
    fn the_ratio_scene_refuses_a_value_no_split_can_have() {
        assert_eq!(ToastText::layout_share(0.0), None);
        assert_eq!(ToastText::layout_share(1.0), None);
        assert_eq!(ToastText::layout_share(f64::NAN), None);
        assert_eq!(ToastText::layout_share(-0.5), None);
    }

    #[test]
    fn the_display_scene_is_silent_on_a_single_display_desktop() {
        assert_eq!(
            ToastText::display_name("Studio Display", 2),
            Some(ToastText::new("Studio Display"))
        );
        assert_eq!(
            ToastText::display_name("Studio Display", 1),
            None,
            "one display needs no name: there is nowhere else to land"
        );
        assert_eq!(ToastText::display_name("", 2), None, "no name, no hint");
        assert_eq!(
            ToastText::display_name("  Studio Display  ", 2),
            Some(ToastText::new("Studio Display")),
            "the system name is copied trimmed, never padded"
        );
    }
}
