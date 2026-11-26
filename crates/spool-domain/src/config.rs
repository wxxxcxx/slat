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
    pub focus: BackdropStateConfig,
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
            focus: BackdropStateConfig::new(
                BackdropColor::None,
                BackdropColor::Semantic(PresentationColor::White),
            ),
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

/// User-facing switch for the stand-in controls and their blur band.
///
/// `enabled = false` restores the pre-controls stand-in exactly: no band, no
/// buttons, no capability reads. `blur = false` keeps the buttons but leaves
/// the snapshot's own traffic lights uncovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandInControlsConfig {
    pub enabled: bool,
    pub blur: bool,
}

impl Default for StandInControlsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            blur: true,
        }
    }
}

/// Window-rule switches from the canonical config document.
///
/// The ordered rule list and its matching semantics arrive with the rules
/// slice; the config validator currently accepts only an empty `rules` array,
/// so this type is the complete rule configuration the engine can observe
/// today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleSet {
    /// Global kill switch. `false` means no rule is evaluated or applied.
    pub enabled: bool,
    /// Whether the daemon evaluates rules for windows that already exist.
    pub adopt_existing: bool,
}

impl Default for RuleSet {
    fn default() -> Self {
        Self {
            enabled: true,
            adopt_existing: false,
        }
    }
}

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
            key_bindings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_RATIO_PRESETS, LayoutConfig, RuleSet};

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

    #[test]
    fn window_rules_start_enabled_without_adopting_existing_windows() {
        let rule_set = RuleSet::default();
        assert!(rule_set.enabled);
        assert!(!rule_set.adopt_existing);
    }
}
