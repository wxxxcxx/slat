//! Pure core layout parameters independent of presentation and platform layers.

use crate::Rect;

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
