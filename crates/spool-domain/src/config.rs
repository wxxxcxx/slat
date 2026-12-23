//! User-configurable layout values shared by the daemon, CLI, and config loader.

use crate::presentation::{BackdropColor, PresentationColor};
use crate::{KeyBinding, Rect};

/// Smallest focused share a ratio shortcut may produce.
pub const RATIO_SHARE_MIN: f64 = 0.1;
/// Largest focused share a ratio shortcut may produce.
pub const RATIO_SHARE_MAX: f64 = 0.9;
/// Default step for the grow/shrink ratio shortcuts.
pub const DEFAULT_RATIO_STEP: f64 = 0.05;
/// Default cycle presets, expressed as the focused window's own share.
pub const DEFAULT_RATIO_PRESETS: [f64; 7] = [0.2, 1.0 / 3.0, 0.382, 0.5, 0.618, 2.0 / 3.0, 0.8];

/// How a Space Switch synthesizes its system transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchAnimation {
    System,
    Stretch,
    Instant,
}

impl SpaceSwitchAnimation {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "stretch" => Some(Self::Stretch),
            "instant" => Some(Self::Instant),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Stretch => "stretch",
            Self::Instant => "instant",
        }
    }
}

/// The mode in force when no `spaceSwitchAnimation` is configured.
pub const SPACE_SWITCH_ANIMATION_DEFAULT: SpaceSwitchAnimation = SpaceSwitchAnimation::System;
/// The single runtime default for `spaceStretchDurationMs`.
pub const SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS: u32 = 250;
/// Inclusive upper bound for `spaceStretchDurationMs`.
pub const SPACE_STRETCH_DURATION_MAX_MS: u32 = 1000;
/// The single runtime default for `layoutTransitionDurationMs`.
pub const LAYOUT_TRANSITION_DURATION_DEFAULT_MS: u32 = 700;
/// Inclusive upper bound for `layoutTransitionDurationMs`; 0 turns transitions off.
pub const LAYOUT_TRANSITION_DURATION_MAX_MS: u32 = 1000;
/// Default stand-in fade-out duration when a real window is restored, in ms.
pub const STANDIN_FADE_OUT_DURATION_DEFAULT_MS: u32 = 500;
/// Inclusive upper bound for `standInFadeOutDurationMs`; 0 disables the fade.
pub const STANDIN_FADE_OUT_DURATION_MAX_MS: u32 = 2000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutPadding {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

impl Default for LayoutPadding {
    fn default() -> Self {
        Self {
            top: 6.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0,
        }
    }
}

impl LayoutPadding {
    /// Inset `rect` by each side's own padding. Widths and heights clamp at
    /// zero, matching the Space area calculation the tiled layout uses.
    pub fn inset(&self, rect: Rect) -> Rect {
        Rect::new(
            rect.origin.x + self.left,
            rect.origin.y + self.top,
            (rect.size.width - self.left - self.right).max(0.0),
            (rect.size.height - self.top - self.bottom).max(0.0),
        )
    }

    /// The widest of the four insets, retained for compatibility with callers
    /// that need one uniform width; maximize geometry uses [`Self::inset`] so
    /// an asymmetric padding is respected per side.
    pub fn largest_inset(&self) -> f64 {
        self.top.max(self.bottom).max(self.left.max(self.right))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffscreenCorner {
    BottomLeft,
    BottomRight,
    Left,
    Right,
}

impl OffscreenCorner {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "bottomLeft" => Some(Self::BottomLeft),
            "bottomRight" => Some(Self::BottomRight),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusWrapping {
    Off,
    On,
    Force,
    Workspace,
}

impl FocusWrapping {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "yes" | "on" | "true" => Some(Self::On),
            "no" | "off" | "false" => Some(Self::Off),
            "force" => Some(Self::Force),
            "workspace" => Some(Self::Workspace),
            _ => None,
        }
    }
}

/// One backdrop state's user-facing colours. Both default to the built-in
/// presentation values, so omitting the table changes nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropStateConfig {
    pub background: BackdropColor,
    pub border: BackdropColor,
}

impl BackdropStateConfig {
    const fn new(background: BackdropColor, border: BackdropColor) -> Self {
        Self { background, border }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BackdropConfig {
    pub enabled: bool,
    pub drag_source: BackdropStateConfig,
    pub drag_target: BackdropStateConfig,
    pub drag_target_active: BackdropStateConfig,
    pub split_resize: BackdropStateConfig,
    pub maximized: BackdropStateConfig,
}

impl Default for BackdropConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            // Scheme A (`window-drag-redesign` §2.3), kept in step with
            // `BackdropPresentationSpec::default()`: the source is a pale
            // empty-slot placeholder, an unhovered candidate paints nothing,
            // and the hovered target a soft dark veil under an accent hairline.
            drag_source: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
            ),
            drag_target: BackdropStateConfig::new(BackdropColor::None, BackdropColor::None),
            drag_target_active: BackdropStateConfig::new(
                BackdropColor::Rgba(18, 20, 24, 72),
                BackdropColor::Semantic(PresentationColor::Accent),
            ),
            split_resize: BackdropStateConfig::new(BackdropColor::None, BackdropColor::None),
            maximized: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
            ),
        }
    }
}

/// User-facing switch for the stand-in controls and their hover band.
///
/// `enabled = false` restores the pre-controls stand-in exactly: no band, no
/// buttons, no capability reads. The snapshot picture is always the sharp
/// capture; the whole-picture Gaussian blur and its `blur`/`blur_radius`
/// configuration were removed in Item 202. Older configs that still carry a
/// `standinControls.blur` key load with an unknown-key warning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInControlsConfig {
    pub enabled: bool,
}

impl Default for StandInControlsConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Where the Toast notification card sits on the display's visible frame.
/// `"top"` is accepted in config as a backwards-compatible alias for
/// `TopCenter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastPosition {
    TopLeft,
    TopCenter,
    TopRight,
    #[default]
    Center,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl ToastPosition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopCenter => "top-center",
            Self::TopRight => "top-right",
            Self::Center => "center",
            Self::BottomLeft => "bottom-left",
            Self::BottomCenter => "bottom-center",
            Self::BottomRight => "bottom-right",
        }
    }

    /// Parse a config string into a [`ToastPosition`]. Legacy `"top"` maps to
    /// [`Self::TopCenter`].
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "top-left" => Some(Self::TopLeft),
            "top-center" | "top" => Some(Self::TopCenter),
            "top-right" => Some(Self::TopRight),
            "center" => Some(Self::Center),
            "bottom-left" => Some(Self::BottomLeft),
            "bottom-center" => Some(Self::BottomCenter),
            "bottom-right" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub const fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    pub const fn is_bottom(self) -> bool {
        matches!(
            self,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight
        )
    }
}

/// The transient Toast notification drawn on each display's Toast window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastConfig {
    pub enabled: bool,
    /// How long an `Info` Toast stays fully opaque, in milliseconds.
    pub duration_ms: u32,
    pub position: ToastPosition,
    /// Whether the container casts its default shadow.
    pub shadow: bool,
    /// The container's border; `width = 0` (the default) paints none.
    pub stroke: ToastStrokeConfig,
}

impl Default for ToastConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_ms: TOAST_DEFAULT_DURATION_MS,
            position: ToastPosition::Center,
            shadow: true,
            stroke: ToastStrokeConfig::default(),
        }
    }
}

/// User-facing border for the Toast plate. The colour accepts the same forms as
/// every other presentation colour; a zero width keeps the border off, so a
/// user only raises `width` once they want a visible edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastStrokeConfig {
    pub color: BackdropColor,
    pub width: f64,
}

impl Default for ToastStrokeConfig {
    fn default() -> Self {
        Self {
            color: crate::presentation::TOAST_STROKE_COLOR,
            width: crate::presentation::TOAST_STROKE_WIDTH_OFF,
        }
    }
}

pub const TOAST_DEFAULT_DURATION_MS: u32 = 800;

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutConfig {
    /// Inset from the display's visible frame to the Space's inner area.
    pub space_padding: LayoutPadding,
    /// Uniform inset from each container rect to its usable (window) rect.
    /// Adjacent windows are therefore `2 * container_padding` apart.
    pub container_padding: f64,
    pub loop_hz: u32,
    pub floating_move_step: f64,
    pub offscreen_corner: OffscreenCorner,
    pub snapshot_refresh_interval_ms: i64,
    pub min_container_size: crate::Size,
    pub window_corner_radius: f64,
    pub focus_wrapping: FocusWrapping,
    pub backdrop: BackdropConfig,
    pub standin_controls: StandInControlsConfig,
    /// Preset focused shares visited by the cycle shortcut, ascending.
    pub ratio_presets: Vec<f64>,
    /// Focused-share delta applied by the grow/shrink shortcuts.
    pub ratio_step: f64,
    /// System-tween permission for the direct-write path (ADR-0044 §5):
    /// `true` lets fitting layout targets write with animation intent and
    /// keeps Floating Move animated; `false` makes every direct write
    /// instant (a park-path flight is still available to non-fitting
    /// targets). Floating Move, which has no stand-in, always reads this
    /// switch.
    pub window_frame_animation: bool,
    /// Whether layout changes animate at all (ADR-0044): the total switch.
    /// Off means both paths write instantly — direct writes lose their
    /// animation intent and parked windows land without a flight.
    pub layout_transition_animation: bool,
    /// Engine layout-transition timeline duration, in milliseconds (ADR-0046
    /// §2 as amended); 0 disables animation exactly like the animation switch.
    pub layout_transition_duration_ms: u32,
    /// Which synthesized transition a Space Switch uses.
    pub space_switch_animation: SpaceSwitchAnimation,
    /// Milliseconds of Stretched Swipe; only used by `Stretch`.
    pub space_stretch_duration_ms: u32,
    /// Fade-out duration when a stand-in gives way to its restored real
    /// window, in milliseconds; 0 hides immediately.
    pub standin_fade_out_duration_ms: u32,
    /// The transient Toast hint (`.scratch/toast/spec.md`).
    pub toast: ToastConfig,
    pub key_bindings: Vec<KeyBinding>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            space_padding: LayoutPadding::default(),
            container_padding: 6.0,
            loop_hz: 60,
            floating_move_step: 24.0,
            offscreen_corner: OffscreenCorner::BottomRight,
            snapshot_refresh_interval_ms: 500,
            min_container_size: crate::Size::new(80.0, 80.0),
            window_corner_radius: 10.0,
            focus_wrapping: FocusWrapping::Off,
            backdrop: BackdropConfig::default(),
            standin_controls: StandInControlsConfig::default(),
            ratio_presets: DEFAULT_RATIO_PRESETS.to_vec(),
            ratio_step: DEFAULT_RATIO_STEP,
            window_frame_animation: true,
            layout_transition_animation: true,
            layout_transition_duration_ms: LAYOUT_TRANSITION_DURATION_DEFAULT_MS,
            space_switch_animation: SPACE_SWITCH_ANIMATION_DEFAULT,
            space_stretch_duration_ms: SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
            standin_fade_out_duration_ms: STANDIN_FADE_OUT_DURATION_DEFAULT_MS,
            toast: ToastConfig::default(),
            key_bindings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
