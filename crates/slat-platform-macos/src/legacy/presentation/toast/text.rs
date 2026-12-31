//! The Toast's copy and its text contract.
//!
//! Every literal a Toast can say lives here so the daemon never composes a
//! sentence; [`ToastText`] is the contract the daemon produces through pure
//! constructors and the platform renders line by line.

use crate::legacy::{PauseReason, WindowClass};

/// Every literal the Toast can say (`.scratch/toast/spec.md` scenes 2–6). The
/// copy lives here so the daemon never composes a sentence.
pub const TOAST_TILING_ON: &str = "TILING ON";
pub const TOAST_TILING_OFF: &str = "TILING OFF";
pub const TOAST_TILING_PAUSED: &str = "TILING PAUSED";
pub const TOAST_MAXIMIZE_ON: &str = "MAXIMIZE ON";
pub const TOAST_MAXIMIZE_OFF: &str = "MAXIMIZE OFF";
pub const TOAST_FLOATING: &str = "FLOATING";
pub const TOAST_TILING: &str = "TILING";
/// Decimal places for the ratio scene (`0.618`). Trailing zeros are trimmed
/// afterwards, so `0.5` reads as `0.5` and not `0.500`.
pub const TOAST_SHARE_DECIMALS: usize = 3;
/// The reason line the pause scene puts under `TILING PAUSED`.
pub const TOAST_REASON_STAGE_MANAGER: &str = "Stage Manager";

/// The semantic severity of a Toast notification.
///
/// Controls the icon badge, accent tint, default minimum dwell duration, and
/// whether a newer Toast replaces an in-flight one (`Info`) or stacks
/// (`Success`, `Warning`, `Error`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl ToastLevel {
    /// Minimum default dwell duration in milliseconds when the caller does not
    /// specify an explicit `duration_ms` override.
    pub const fn min_default_duration_ms(self) -> u32 {
        match self {
            Self::Info => 0,
            Self::Success => 1500,
            Self::Warning => 2200,
            Self::Error => 3000,
        }
    }

    /// SF Symbol name for the notification badge.
    pub const fn symbol_name(self) -> &'static str {
        match self {
            Self::Info => "info.circle.fill",
            Self::Success => "checkmark.circle.fill",
            Self::Warning => "exclamationmark.triangle.fill",
            Self::Error => "xmark.circle.fill",
        }
    }
}

/// The text and semantics contract for one Toast notification: a primary title,
/// an optional secondary detail line, a semantic [`ToastLevel`], and an
/// optional caller-specified display duration (`duration_ms`).
///
/// The literal strings live here so the daemon never invents copy and the
/// platform never composes a sentence. Every scene of the toast spec has its
/// own constructor on this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastText {
    pub primary: String,
    pub secondary: Option<String>,
    pub level: ToastLevel,
    /// Optional caller override for the dwell duration in milliseconds.
    /// `None` uses the spec's configured/level default.
    pub duration_ms: Option<u32>,
}

impl ToastText {
    /// One line of `Info` text.
    pub fn new(primary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: None,
            level: ToastLevel::Info,
            duration_ms: None,
        }
    }

    /// One primary line with a secondary detail line (`Info` level).
    pub fn with_secondary(primary: impl Into<String>, secondary: impl Into<String>) -> Self {
        Self {
            primary: primary.into(),
            secondary: Some(secondary.into()),
            level: ToastLevel::Info,
            duration_ms: None,
        }
    }

    /// Construct an `Info` notification.
    pub fn info(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Info)
    }

    /// Construct a `Success` notification.
    pub fn success(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Success)
    }

    /// Construct a `Warning` notification.
    pub fn warning(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Warning)
    }

    /// Construct an `Error` notification.
    pub fn error(primary: impl Into<String>) -> Self {
        Self::new(primary).with_level(ToastLevel::Error)
    }

    /// Attach or replace the secondary detail line.
    pub fn with_detail(mut self, secondary: impl Into<String>) -> Self {
        self.secondary = Some(secondary.into());
        self
    }

    /// Set the semantic [`ToastLevel`].
    pub const fn with_level(mut self, level: ToastLevel) -> Self {
        self.level = level;
        self
    }

    /// Override the display dwell duration in milliseconds for this call.
    pub const fn with_duration_ms(mut self, duration_ms: u32) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    /// Every incoming Toast replaces the previous in-flight Toast in-place at
    /// the exact same anchor position (no vertical offset or translucent
    /// ghosting behind the new card).
    pub const fn replaces_in_place(&self) -> bool {
        true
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
            .then(|| Self::new(format!("Space {ordinal} / {total}")))
    }

    /// The tiling switch scene: `TILING ON` / `TILING OFF`.
    pub fn tiling(enabled: bool) -> Self {
        Self::switch(TOAST_TILING_ON, TOAST_TILING_OFF, enabled)
    }

    /// The Maximize switch scene: `MAXIMIZE ON` / `MAXIMIZE OFF`.
    ///
    /// The Maximize hotkey enters per-window Maximize and exits it again
    /// (ADR-0023 2026-12-19 Amendment); this is what a real transition says.
    pub fn maximize(enabled: bool) -> Self {
        Self::switch(TOAST_MAXIMIZE_ON, TOAST_MAXIMIZE_OFF, enabled)
    }

    /// The boolean-switch shape both switch scenes share: the copy a flag
    /// reads as.
    fn switch(on: &str, off: &str, enabled: bool) -> Self {
        Self::new(if enabled { on } else { off })
    }

    /// The Stage Manager pause scene: `TILING PAUSED` with the reason below
    /// it, styled as a `Warning` notification.
    pub fn pause(reason: PauseReason) -> Self {
        Self::with_secondary(TOAST_TILING_PAUSED, pause_reason_label(reason))
            .with_level(ToastLevel::Warning)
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

    /// Warning toast for a container move to Space / Display that could not
    /// execute. Returns `None` for successful moves (`Moved`).
    pub fn container_move_refused(outcome: crate::legacy::ContainerMoveOutcome) -> Option<Self> {
        use crate::legacy::ContainerMoveOutcome::*;
        let message = match outcome {
            Moved | Noop => return None,
            TargetSpaceFullscreen => "Cannot move to fullscreen Space",
            RequiresTilingContainer => "Floating window cannot move across displays",
            NoNeighbour => "No display in that direction",
            NoFocusedContainer => "No focused window to move",
            MovedFollowFailed => "Moved window, but could not follow",
            Unsupported | Failed | Partial => "Could not move window",
        };
        Some(Self::warning(message))
    }

    /// Warning toast when a Space target (step or index) cannot be resolved.
    pub fn space_target_unavailable(target: &crate::legacy::SpaceTarget) -> Self {
        match target {
            crate::legacy::SpaceTarget::Index(index) => {
                Self::warning("Target Space not found").with_detail(format!("Space {index}"))
            }
            crate::legacy::SpaceTarget::Step(_) | crate::legacy::SpaceTarget::StepWrap(_) => {
                Self::warning("No Space in that direction")
            }
            crate::legacy::SpaceTarget::Id(_) => Self::warning("Target Space not found"),
        }
    }

    /// Warning toast for a Space switch that did not execute.
    pub fn space_switch_refused(outcome: crate::legacy::SpaceSwitchCommandOutcome) -> Option<Self> {
        use crate::legacy::SpaceSwitchCommandOutcome::*;
        let message = match outcome {
            Switched | SwitchedFocusFailed | Superseded | Noop => return None,
            Unsupported | Failed => "Could not switch Space",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a Space lifecycle command that could not execute.
    pub fn space_create_refused(outcome: crate::legacy::CreateSpaceOutcome) -> Option<Self> {
        match outcome {
            crate::legacy::CreateSpaceOutcome::Created(_) => None,
            crate::legacy::CreateSpaceOutcome::Failed
            | crate::legacy::CreateSpaceOutcome::Unsupported => {
                Some(Self::warning("Could not create Space"))
            }
        }
    }

    pub fn space_destroy_refused(outcome: crate::legacy::DestroySpaceOutcome) -> Option<Self> {
        use crate::legacy::DestroySpaceOutcome::*;
        let message = match outcome {
            Destroyed(_) => return None,
            Refused => "Cannot destroy this Space",
            NotFound => "Target Space not found",
            Failed | Unsupported => "Could not destroy Space",
        };
        Some(Self::warning(message))
    }

    pub fn space_move_refused(outcome: crate::legacy::MoveSpaceOutcome) -> Option<Self> {
        use crate::legacy::MoveSpaceOutcome::*;
        let message = match outcome {
            Moved { .. } | NoChange(_) => return None,
            OutOfRange => "Cannot move Space further",
            Refused | Failed | Unsupported => "Could not reorder Space",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a display focus command that did not execute.
    pub fn display_focus_refused(outcome: crate::legacy::DisplayFocusOutcome) -> Option<Self> {
        use crate::legacy::DisplayFocusOutcome::*;
        let message = match outcome {
            Focused | Noop => return None,
            NoNeighbour => "No display in that direction",
            Failed => "Could not focus display",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a focus command that found no navigable target.
    pub fn focus_refused(command: crate::legacy::FocusCommand, maximizing: bool) -> Self {
        if maximizing {
            return Self::warning("Focus navigation disabled while maximized");
        }
        use crate::legacy::FocusCommand::*;
        let message = match command {
            Floating => "No floating window on this Space",
            Tiling => "No tiled window on this Space",
            ToggleLayer => "No window on the other layer",
            Left | Right | Up | Down | Next | Prev | First | Last => "No window in that direction",
        };
        Self::warning(message)
    }

    /// Warning toast for a swap command that could not execute.
    pub fn swap_refused(rejection: crate::legacy::ContainerSwapRejection) -> Self {
        use crate::legacy::ContainerSwapRejection::*;
        let message = match rejection {
            NoNeighbour => "No window to swap in that direction",
            NoFocusedContainer => "No focused window to swap",
            Busy => "Layout busy, try again",
            SameContainer | NotFound | OverlappingSubtrees | CrossTree | UnsupportedContainer => {
                "Cannot swap windows"
            }
        };
        Self::warning(message)
    }

    pub fn swap_disabled_while_maximized() -> Self {
        Self::warning("Swap disabled while maximized")
    }

    /// Warning toast for a ratio edit that could not execute.
    pub fn ratio_edit_refused(outcome: crate::legacy::SlotProfileEditOutcome) -> Option<Self> {
        use crate::legacy::SlotProfileEditOutcome::*;
        let message = match outcome {
            Applied => return None,
            NoFocusedTilingWindow => "Only tiled windows can resize ratio",
            NoRatioNeighbour => "Need at least two tiled windows to resize",
            Busy => "Layout busy, try again",
            NoActiveSpace | InvalidSlot | InvalidRatio | NoResetSnapshot => {
                "Cannot adjust window ratio"
            }
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a window layer toggle that could not execute.
    pub fn window_layer_refused() -> Self {
        Self::warning("Cannot toggle window layer")
    }

    /// Warning toast for a Maximize command that could not execute.
    pub fn maximize_refused(outcome: crate::legacy::MaximizeOutcome) -> Option<Self> {
        use crate::legacy::MaximizeOutcome::*;
        let message = match outcome {
            Entered | Exited => return None,
            NoFocusedWindow => "No focused window to maximize",
            Unsupported => "Window cannot be maximized",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a native fullscreen command that could not execute.
    pub fn fullscreen_refused(outcome: crate::legacy::FullscreenOutcome) -> Option<Self> {
        use crate::legacy::FullscreenOutcome::*;
        let message = match outcome {
            Entered | Exited | AlreadyFullscreen | NotFullscreen => return None,
            NoFocusedWindow => "No focused window",
            Unsupported => "Window does not support fullscreen",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a close-window command that could not execute.
    pub fn close_window_refused(outcome: crate::legacy::CloseWindowOutcome) -> Option<Self> {
        use crate::legacy::CloseWindowOutcome::*;
        let message = match outcome {
            Closed => return None,
            NoFocusedWindow => "No focused window",
            Unsupported => "Cannot close window",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a quit-app command that could not execute.
    pub fn quit_app_refused(outcome: crate::legacy::QuitAppOutcome) -> Option<Self> {
        use crate::legacy::QuitAppOutcome::*;
        let message = match outcome {
            Terminated => return None,
            Protected => "Protected app cannot be quit",
            NoFrontmostApp => "No active app to quit",
            Unsupported => "Cannot quit app",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a floating move that could not execute.
    pub fn floating_move_refused(outcome: crate::legacy::FloatingMoveOutcome) -> Option<Self> {
        use crate::legacy::FloatingMoveOutcome::*;
        let message = match outcome {
            Applied | Clamped(_) => return None,
            NoFloatingFocus => "No focused floating window",
            Refused => "Window cannot be moved",
            Failed => "Could not move window",
        };
        Some(Self::warning(message))
    }

    /// Warning toast for a window insert command that could not execute.
    pub fn insert_refused(error: crate::legacy::WindowInsertError) -> Self {
        use crate::legacy::WindowInsertError::*;
        let message = match error {
            NoFocusedWindow => "No focused window",
            Busy => "Layout busy, try again",
            _ => "Cannot reorder window",
        };
        Self::warning(message)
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
