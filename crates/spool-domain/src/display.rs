//! Display, Space, pointer, and Space-switching read values.

use crate::{DisplayId, Rect, SpaceId, SpaceType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceInfo {
    pub id: SpaceId,
    pub kind: SpaceType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    pub id: DisplayId,
    pub frame: Rect,
    pub visible_frame: Rect,
    pub menu_bar_height: f64,
    /// `None` means the Space inventory could not be read. `Some(vec![])`
    /// is a real empty result and must remain distinguishable from failure.
    pub spaces: Option<Vec<SpaceInfo>>,
    pub current_space: Option<SpaceId>,
    pub name: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchOutcome {
    Switched,
    Noop,
    Unsupported,
    Failed,
}

impl SpaceSwitchOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchCommandOutcome {
    Switched,
    SwitchedFocusFailed,
    Noop,
    Unsupported,
    Failed,
}

impl SpaceSwitchCommandOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::SwitchedFocusFailed => "switchedFocusFailed",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

impl From<SpaceSwitchOutcome> for SpaceSwitchCommandOutcome {
    fn from(outcome: SpaceSwitchOutcome) -> Self {
        match outcome {
            SpaceSwitchOutcome::Switched => Self::Switched,
            SpaceSwitchOutcome::Noop => Self::Noop,
            SpaceSwitchOutcome::Unsupported => Self::Unsupported,
            SpaceSwitchOutcome::Failed => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayInfo, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome};
    use crate::{DisplayId, Rect, SpaceId};

    #[test]
    fn display_type_preserves_names_and_unknown_identifiers() {
        for id in ["Main", "", "37D8832A-2D66-02CA-B9F7-8F30A301B230"] {
            let display = DisplayInfo {
                id: DisplayId(id.into()),
                frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
                visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(1),
                    kind: crate::SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(1)),
                name: "Display".into(),
                is_active: true,
            };
            assert_eq!(display.id.0, id);
        }
    }

    #[test]
    fn unavailable_spaces_are_not_the_same_as_an_empty_inventory() {
        let unavailable = DisplayInfo {
            id: DisplayId("first".into()),
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
            menu_bar_height: 25.0,
            spaces: None,
            current_space: None,
            name: "first".into(),
            is_active: true,
        };
        assert_ne!(unavailable.spaces, Some(Vec::new()));
    }

    #[test]
    fn unsupported_space_switching_is_a_real_outcome() {
        assert_ne!(
            SpaceSwitchOutcome::Unsupported,
            SpaceSwitchOutcome::Switched
        );
        assert_ne!(SpaceSwitchOutcome::Unsupported, SpaceSwitchOutcome::Failed);
        assert_eq!(
            SpaceSwitchCommandOutcome::from(SpaceSwitchOutcome::Switched).as_str(),
            "switched"
        );
        assert_eq!(
            SpaceSwitchCommandOutcome::SwitchedFocusFailed.as_str(),
            "switchedFocusFailed"
        );
    }
}
