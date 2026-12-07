//! User-configurable layout values shared by the daemon, CLI, and config loader.

use crate::KeyBinding;
use crate::presentation::{BackdropColor, PresentationColor};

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
    /// The widest of the four insets.
    ///
    /// Maximize's ring is one width on every side, so an asymmetric
    /// `space_padding` collapses to its widest side: the maximized window never
    /// reaches into any side's padding band (ADR-0038 §6).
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
            drag_source: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
            ),
            drag_target: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
            ),
            drag_target_active: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
            ),
            split_resize: BackdropStateConfig::new(
                BackdropColor::Semantic(PresentationColor::Accent),
                BackdropColor::Semantic(PresentationColor::Accent),
            ),
            maximized: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::Accent),
            ),
        }
    }
}

/// Default radius of the stand-in snapshot's blur, in points (Item #159).
///
/// Light on purpose: the snapshot must read as a stand-in at a glance without
/// becoming unreadable.
pub const STANDIN_BLUR_RADIUS_DEFAULT: f64 = 6.0;

/// Upper clamp for the configured blur radius, in points.
pub const STANDIN_BLUR_RADIUS_MAX: f64 = 40.0;

/// User-facing switch for the stand-in controls, their blur band, and the blur
/// over the whole snapshot.
///
/// `enabled = false` restores the pre-controls stand-in exactly: no band, no
/// buttons, no snapshot blur, no capability reads. `blur = false` keeps the
/// buttons but leaves the snapshot unblurred, its own traffic lights visible.
/// `blur_radius` is the snapshot's blur strength in points; `0` shows the
/// decoded capture pixel for pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInControlsConfig {
    pub enabled: bool,
    pub blur: bool,
    pub blur_radius: f64,
}

impl Default for StandInControlsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            blur: true,
            blur_radius: STANDIN_BLUR_RADIUS_DEFAULT,
        }
    }
}

/// The focus ring drawn around the focused window.
///
/// Every visual value is here so a user can make the ring harder or easier to
/// notice without touching the engine: the appearance numbers that used to be
/// built-in constants (`strokeWidth`, `outset`, `glowRadius`, `glowOpacity`) and
/// the rhythm (`pulseCount`, `durationMs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusRingConfig {
    pub enabled: bool,
    pub color: BackdropColor,
    /// How long the ring stays after focus lands, in milliseconds. The pulse
    /// and the fade together fill this budget.
    pub duration_ms: u32,
    /// The stroked outline's width in points.
    pub stroke_width: f64,
    /// How far the ring's outer edge sits outside the window, in points.
    pub outset: f64,
    /// The halo's blur radius in points.
    pub glow_radius: f64,
    /// The halo's peak opacity on top of the stroke's alpha, `0..=1`.
    pub glow_opacity: f64,
    /// How many times the ring dips and returns to full strength before it
    /// fades. `0` means a plain fade with no pulse.
    pub pulse_count: u32,
}

impl Default for FocusRingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            color: BackdropColor::Semantic(PresentationColor::Accent),
            duration_ms: FOCUS_RING_DEFAULT_DURATION_MS,
            stroke_width: FOCUS_RING_DEFAULT_STROKE_WIDTH,
            outset: FOCUS_RING_DEFAULT_OUTSET,
            glow_radius: FOCUS_RING_DEFAULT_GLOW_RADIUS,
            glow_opacity: FOCUS_RING_DEFAULT_GLOW_OPACITY,
            pulse_count: FOCUS_RING_DEFAULT_PULSE_COUNT,
        }
    }
}

/// Default ring lifetime: long enough to be noticed after a focus change, not
/// long enough to linger over the next one.
pub const FOCUS_RING_DEFAULT_DURATION_MS: u32 = 900;
/// Default outline width: 3pt reads as a deliberate marker rather than a
/// hairline.
pub const FOCUS_RING_DEFAULT_STROKE_WIDTH: f64 = 3.0;
/// Default distance from the window's frame to the ring's outer edge. Item
/// #156's "贴窗短柔光" look: a 3pt line whose inner edge sits exactly on the
/// window's real edge, not a detached frame floating 5pt away.
pub const FOCUS_RING_DEFAULT_OUTSET: f64 = 3.0;
/// Default halo blur radius: a soft edge on the stroke, not a wide aura.
pub const FOCUS_RING_DEFAULT_GLOW_RADIUS: f64 = 6.0;
/// Default halo opacity on top of the stroke's alpha: the line identifies the
/// focus, the halo only softens it.
pub const FOCUS_RING_DEFAULT_GLOW_OPACITY: f64 = 0.35;
/// Default number of pulses before the fade.
pub const FOCUS_RING_DEFAULT_PULSE_COUNT: u32 = 2;
/// The most pulses a document may ask for. Each pulse adds two opacity
/// keyframes, and the platform materialises them on the AppKit main thread at
/// every focus change, so the count is bounded rather than left to a typo.
pub const FOCUS_RING_PULSE_COUNT_MAX: u32 = 8;

/// Where the Toast sits on the display. `top` is the only legal value this
/// build supports; `center`/`bottom` are reserved for a later ticket, so the
/// config refuses them instead of silently accepting an unimplemented value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastPosition {
    Top,
}

impl ToastPosition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
        }
    }
}

/// The transient Toast hint drawn on the Interaction Overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastConfig {
    pub enabled: bool,
    /// How long the text stays fully opaque, in milliseconds.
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
            position: ToastPosition::Top,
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
    /// Resolved into [`crate::FocusRingPresentationSpec`] by the engine's
    /// `FocusRingEdge`, so it does reach the presentation layer.
    pub focus_ring: FocusRingConfig,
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
            focus_ring: FocusRingConfig::default(),
            toast: ToastConfig::default(),
            key_bindings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_RATIO_PRESETS, LAYOUT_TRANSITION_DURATION_DEFAULT_MS,
        LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig, LayoutPadding,
        SPACE_STRETCH_DURATION_MAX_MS, SPACE_SWITCH_ANIMATION_DEFAULT,
        SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS, SpaceSwitchAnimation,
    };

    #[test]
    fn the_maximize_ring_takes_the_widest_space_padding_side() {
        let uniform = LayoutPadding::default();
        assert_eq!(uniform.largest_inset(), 6.0);
        let asymmetric = LayoutPadding {
            top: 4.0,
            bottom: 10.0,
            left: 2.0,
            right: 8.0,
        };
        assert_eq!(
            asymmetric.largest_inset(),
            10.0,
            "an asymmetric padding still yields one ring width"
        );
        assert_eq!(
            LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            }
            .largest_inset(),
            0.0
        );
    }

    #[test]
    fn window_frame_animation_defaults_to_on() {
        assert!(LayoutConfig::default().window_frame_animation);
    }

    #[test]
    fn layout_transition_defaults_do_not_drift() {
        assert_eq!(LAYOUT_TRANSITION_DURATION_DEFAULT_MS, 700);
        assert_eq!(LAYOUT_TRANSITION_DURATION_MAX_MS, 1000);
        let config = LayoutConfig::default();
        assert!(config.layout_transition_animation);
        assert_eq!(config.layout_transition_duration_ms, 700);
    }

    #[test]
    fn space_switch_animation_modes_round_trip_their_config_strings() {
        for (mode, text) in [
            (SpaceSwitchAnimation::System, "system"),
            (SpaceSwitchAnimation::Stretch, "stretch"),
            (SpaceSwitchAnimation::Instant, "instant"),
        ] {
            assert_eq!(mode.as_str(), text);
            assert_eq!(SpaceSwitchAnimation::parse(text), Some(mode));
        }
        assert_eq!(SpaceSwitchAnimation::parse("System"), None);
        assert_eq!(SpaceSwitchAnimation::parse("animated"), None);
    }

    #[test]
    fn space_switch_animation_defaults_and_range_do_not_drift() {
        assert_eq!(SPACE_SWITCH_ANIMATION_DEFAULT, SpaceSwitchAnimation::System);
        assert_eq!(SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS, 250);
        assert_eq!(SPACE_STRETCH_DURATION_MAX_MS, 1000);
        let config = LayoutConfig::default();
        assert_eq!(
            config.space_switch_animation,
            SPACE_SWITCH_ANIMATION_DEFAULT
        );
        assert_eq!(
            config.space_stretch_duration_ms,
            SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS
        );
    }

    #[test]
    fn layout_defaults_do_not_drift_while_config_is_reworked() {
        let config = LayoutConfig::default();
        assert_eq!(config.container_padding, 6.0);
        assert_eq!(config.loop_hz, 60);
        assert_eq!(config.floating_move_step, 24.0);
        assert_eq!(config.snapshot_refresh_interval_ms, 500);
        assert_eq!(config.window_corner_radius, 10.0);
        assert_eq!(config.min_container_size, crate::Size::new(80.0, 80.0));
        assert_eq!(config.ratio_presets, DEFAULT_RATIO_PRESETS.to_vec());
        assert_eq!(config.ratio_step, 0.05);
        assert!(config.key_bindings.is_empty());
    }
}
