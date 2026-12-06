//! The Toast's copy and its text contract.
//!
//! Every literal a Toast can say lives here so the daemon never composes a
//! sentence; [`ToastText`] is the contract the daemon produces through pure
//! constructors and the platform renders line by line.

use crate::{PauseReason, WindowClass};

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
