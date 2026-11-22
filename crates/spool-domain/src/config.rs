//! User-configurable layout values shared by the daemon, CLI, and config loader.

use crate::KeyBinding;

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
            top: 12.0,
            bottom: 12.0,
            left: 12.0,
            right: 12.0,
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

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutConfig {
    pub padding: LayoutPadding,
    pub gap: f64,
    pub loop_hz: u32,
    pub floating_move_step: f64,
    pub backdrop_spread: f64,
    pub offscreen_corner: OffscreenCorner,
    pub icon_only_threshold: crate::Size,
    pub snapshot_refresh_interval_ms: i64,
    pub min_container_size: crate::Size,
    pub window_corner_radius: f64,
    pub focus_wrapping: FocusWrapping,
    pub key_bindings: Vec<KeyBinding>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            padding: LayoutPadding::default(),
            gap: 12.0,
            loop_hz: 60,
            floating_move_step: 24.0,
            backdrop_spread: 6.0,
            offscreen_corner: OffscreenCorner::BottomRight,
            icon_only_threshold: crate::Size::new(200.0, 150.0),
            snapshot_refresh_interval_ms: 500,
            min_container_size: crate::Size::new(80.0, 80.0),
            window_corner_radius: 10.0,
            focus_wrapping: FocusWrapping::Off,
            key_bindings: Vec::new(),
        }
    }
}
