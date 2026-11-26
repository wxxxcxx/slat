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

/// The one rule for "which display owns this Space" (ADR-0035).
///
/// A Space belongs to the display currently showing it. When several displays
/// show it, the active display wins. When no display shows it, the first
/// display in inventory order that lists it owns it. A Space no display lists
/// has no owner: `None` means "not in any inventory", which is not the same as
/// a display whose Space inventory is empty.
///
/// Every reader that needs this answer — presentation geometry, the `dump`
/// grouping, restore targets and display-focus resolution — calls this
/// function instead of deriving its own rule.
pub fn owner_display(displays: &[DisplayInfo], space: SpaceId) -> Option<&DisplayInfo> {
    owner_display_for_any(displays, std::slice::from_ref(&space))
}

/// [`owner_display`] applied to a window's Space list: the same three tiers,
/// with "showing" and "lists" interpreted as "any of these Spaces".
///
/// A window has no display of its own; its display is the one that owns its
/// Space (ADR-0035). A window reported in more than one Space during a
/// transition resolves through the display that is actually showing one of
/// them.
pub fn owner_display_for_any<'a>(
    displays: &'a [DisplayInfo],
    spaces: &[SpaceId],
) -> Option<&'a DisplayInfo> {
    displays
        .iter()
        .find(|display| display.is_active && shows_any(display, spaces))
        .or_else(|| displays.iter().find(|display| shows_any(display, spaces)))
        .or_else(|| {
            displays.iter().find(|display| {
                display
                    .spaces
                    .as_ref()
                    .is_some_and(|listed| listed.iter().any(|space| spaces.contains(&space.id)))
            })
        })
}

fn shows_any(display: &DisplayInfo, spaces: &[SpaceId]) -> bool {
    display
        .current_space
        .is_some_and(|current| spaces.contains(&current))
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

    fn display_named(
        id: &str,
        is_active: bool,
        current: Option<u64>,
        listed: &[u64],
    ) -> DisplayInfo {
        DisplayInfo {
            id: DisplayId(id.into()),
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
            menu_bar_height: 25.0,
            spaces: Some(
                listed
                    .iter()
                    .map(|id| SpaceInfo {
                        id: SpaceId(*id),
                        kind: crate::SpaceType::UserDesktop,
                    })
                    .collect(),
            ),
            current_space: current.map(SpaceId),
            name: id.into(),
            is_active,
        }
    }

    #[test]
    fn owner_display_prefers_the_display_showing_the_space() {
        let displays = [
            display_named("lists-only", true, Some(2), &[1, 2]),
            display_named("showing", false, Some(1), &[1]),
        ];
        assert_eq!(
            super::owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
            Some("showing"),
            "a display that merely lists the Space does not own it"
        );
    }

    #[test]
    fn owner_display_takes_the_active_display_when_two_show_the_space() {
        let displays = [
            display_named("left", false, Some(1), &[1]),
            display_named("right", true, Some(1), &[1]),
        ];
        assert_eq!(
            super::owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
            Some("right")
        );
    }

    #[test]
    fn owner_display_falls_back_to_the_first_display_listing_a_background_space() {
        let displays = [
            display_named("left", false, Some(1), &[1, 2]),
            display_named("right", true, Some(3), &[3, 2]),
        ];
        assert_eq!(
            super::owner_display(&displays, SpaceId(2)).map(|display| display.id.0.as_str()),
            Some("left"),
            "no display shows the Space, so inventory order decides"
        );
    }

    #[test]
    fn owner_display_on_a_single_display_keeps_the_only_screen_for_every_listed_space() {
        let displays = [display_named("only", true, Some(1), &[1, 2])];
        assert_eq!(
            super::owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
            Some("only")
        );
        assert_eq!(
            super::owner_display(&displays, SpaceId(2)).map(|display| display.id.0.as_str()),
            Some("only"),
            "a background Space still belongs to the only screen"
        );
        assert_eq!(super::owner_display(&displays, SpaceId(9)), None);
    }

    #[test]
    fn owner_display_without_any_display_has_no_answer() {
        assert_eq!(super::owner_display(&[], SpaceId(1)), None);
        assert_eq!(super::owner_display_for_any(&[], &[SpaceId(1)]), None);
        assert_eq!(super::owner_display_for_any(&[], &[]), None);
    }

    #[test]
    fn owner_display_distinguishes_an_unknown_space_from_an_empty_inventory() {
        let unreadable = DisplayInfo {
            spaces: None,
            ..display_named("unreadable", true, None, &[])
        };
        assert_eq!(
            super::owner_display(&[unreadable], SpaceId(1)),
            None,
            "an unreadable inventory cannot own a Space"
        );
        let empty = display_named("empty", true, None, &[]);
        assert_eq!(
            super::owner_display(&[empty], SpaceId(1)),
            None,
            "an empty inventory cannot own a Space either"
        );
        let listed = display_named("listed", true, Some(1), &[1]);
        assert!(super::owner_display(&[listed], SpaceId(1)).is_some());
    }

    #[test]
    fn owner_display_for_a_window_space_list_uses_the_same_rule() {
        let displays = [
            display_named("left", false, Some(1), &[1, 2]),
            display_named("right", true, Some(9), &[3, 2, 9]),
        ];
        assert_eq!(
            super::owner_display_for_any(&displays, &[SpaceId(2), SpaceId(9)])
                .map(|display| display.id.0.as_str()),
            Some("right"),
            "one of the window's Spaces is shown by the active display"
        );
        assert_eq!(
            super::owner_display_for_any(&displays, &[SpaceId(2)])
                .map(|display| display.id.0.as_str()),
            Some("left"),
            "with no Space shown, the first listing display owns it"
        );
        assert_eq!(super::owner_display_for_any(&displays, &[]), None);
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
