//! Pure focus directions, ownership, navigation commands, and split orientation.

use crate::LogicalWindowId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitOrientation {
    Horizontal,
    Vertical,
}

impl SplitOrientation {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "horizontal" => Some(Self::Horizontal),
            "vertical" => Some(Self::Vertical),
            _ => None,
        }
    }

    pub const fn flipped(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

impl FocusDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    pub const fn is_before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }

    pub const fn orientation(self) -> SplitOrientation {
        match self {
            Self::Left | Self::Right => SplitOrientation::Horizontal,
            Self::Up | Self::Down => SplitOrientation::Vertical,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusOwner {
    Tiling(LogicalWindowId),
    Floating(LogicalWindowId),
    None,
}

impl FocusOwner {
    pub const fn tiling_window_id(self) -> Option<LogicalWindowId> {
        match self {
            Self::Tiling(window_id) => Some(window_id),
            Self::Floating(_) | Self::None => None,
        }
    }

    pub const fn floating_window_id(self) -> Option<LogicalWindowId> {
        match self {
            Self::Floating(window_id) => Some(window_id),
            Self::Tiling(_) | Self::None => None,
        }
    }

    pub const fn is_floating(self) -> bool {
        matches!(self, Self::Floating(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusCommand {
    Left,
    Right,
    Up,
    Down,
    Next,
    Prev,
    First,
    Last,
    Floating,
    Tiling,
    ToggleLayer,
}

impl FocusCommand {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" | "h" => Some(Self::Left),
            "right" | "l" => Some(Self::Right),
            "up" | "k" => Some(Self::Up),
            "down" | "j" => Some(Self::Down),
            "next" | "n" => Some(Self::Next),
            "prev" => Some(Self::Prev),
            "first" | "home" => Some(Self::First),
            "last" | "end" => Some(Self::Last),
            "floating" | "float" => Some(Self::Floating),
            "tiling" | "tile" => Some(Self::Tiling),
            "togglelayer" => Some(Self::ToggleLayer),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
            Self::Next => "next",
            Self::Prev => "prev",
            Self::First => "first",
            Self::Last => "last",
            Self::Floating => "floating",
            Self::Tiling => "tiling",
            Self::ToggleLayer => "toggleLayer",
        }
    }

    pub const fn direction(self) -> Option<FocusDirection> {
        match self {
            Self::Left => Some(FocusDirection::Left),
            Self::Right => Some(FocusDirection::Right),
            Self::Up => Some(FocusDirection::Up),
            Self::Down => Some(FocusDirection::Down),
            Self::Next
            | Self::Prev
            | Self::First
            | Self::Last
            | Self::Floating
            | Self::Tiling
            | Self::ToggleLayer => None,
        }
    }
}
