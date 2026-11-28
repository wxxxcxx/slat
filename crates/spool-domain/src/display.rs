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
    owner_display_with_rule(displays, space).map(|owned| owned.display)
}

/// Which tier of the ownership rule named the display.
///
/// The `dump` reports this so a reader can tell a live "the display is showing
/// this Space" answer from a weaker "no display shows it, so inventory order
/// decides" one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerRule {
    /// A display is showing the Space (or one of a window's Spaces), and no
    /// active-display tie-break was needed.
    Showing,
    /// Several displays are showing the Space; the active one owns it.
    ActiveShowing,
    /// No display is showing the Space; the first display listing it owns it.
    ListedOnly,
}

/// An owner display together with the rule tier that selected it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnedDisplay<'a> {
    pub display: &'a DisplayInfo,
    pub rule: OwnerRule,
}

/// [`owner_display`] with the rule tier it matched.
pub fn owner_display_with_rule(
    displays: &[DisplayInfo],
    space: SpaceId,
) -> Option<OwnedDisplay<'_>> {
    owner_display_for_any_with_rule(displays, std::slice::from_ref(&space))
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
    owner_display_for_any_with_rule(displays, spaces).map(|owned| owned.display)
}

/// [`owner_display_for_any`] with the rule tier it matched.
pub fn owner_display_for_any_with_rule<'a>(
    displays: &'a [DisplayInfo],
    spaces: &[SpaceId],
) -> Option<OwnedDisplay<'a>> {
    let showing_count = displays
        .iter()
        .filter(|display| shows_any(display, spaces))
        .count();
    if showing_count > 0 {
        let display = displays
            .iter()
            .find(|display| display.is_active && shows_any(display, spaces))
            .or_else(|| displays.iter().find(|display| shows_any(display, spaces)))?;
        return Some(OwnedDisplay {
            display,
            rule: if showing_count > 1 && display.is_active {
                OwnerRule::ActiveShowing
            } else {
                OwnerRule::Showing
            },
        });
    }
    displays
        .iter()
        .find(|display| {
            display
                .spaces
                .as_ref()
                .is_some_and(|listed| listed.iter().any(|space| spaces.contains(&space.id)))
        })
        .map(|display| OwnedDisplay {
            display,
            rule: OwnerRule::ListedOnly,
        })
}

fn shows_any(display: &DisplayInfo, spaces: &[SpaceId]) -> bool {
    display
        .current_space
        .is_some_and(|current| spaces.contains(&current))
}

/// The Owned Space of this display: the Space it is showing and that Spool
/// takes over, or `None` when the display takes none right now.
///
/// A display showing a native fullscreen Space does not take over (multi-display
/// spec §6.1): that Space is the system's own, so Spool neither adopts its
/// windows nor lays it out. A display whose current Space is unreadable has no
/// Owned Space either — there is nothing to name without guessing one. An
/// unknown Space kind stays owned: only a Space the display names as current
/// *and* lists as `FullscreenApp` is excluded, which is the same fact
/// [`current_space_is_fullscreen`] answers. See GLOSSARY.md "Owned Space".
pub fn owned_current_space(display: &DisplayInfo) -> Option<SpaceId> {
    if current_space_is_fullscreen(display) {
        return None;
    }
    display.current_space
}

/// Whether `space` is a native fullscreen Space some display is showing.
///
/// The same fact [`current_space_is_fullscreen`] answers, asked about a
/// `SpaceId` a caller already holds (for example the Space a display/Space
/// reader named). A Space no display shows — or one whose kind is unknown — is
/// not fullscreen, so it stays usable as a fallback answer.
pub fn space_is_fullscreen(displays: &[DisplayInfo], space: SpaceId) -> bool {
    displays
        .iter()
        .any(|display| display.current_space == Some(space) && current_space_is_fullscreen(display))
}

/// Which Visible Space may adopt a window, from its live Space list (§2.1).
///
/// A Space is Visible when some display reports it as `current_space`. The
/// window's list and that set are intersected:
///
/// - empty: the window is on a Space no display is showing, so no Visible
///   Space may adopt it;
/// - one Space: it is the answer;
/// - more than one (a Space transition can report source and target): the
///   active display showing one of them decides, then the owning `DisplayId`
///   order, so two passes agree on the same chain.
///
/// Live membership is the only adoption criterion; display geometry is never a
/// substitute. See [`geometry_hint_display`] for the sole fallback, which
/// applies when membership cannot be read at all.
///
/// A native fullscreen Space never answers: it is Visible, but Spool does not
/// take it over (spec §6.2), so a window living there joins no chain even when a
/// display reports the Space as current. The exclusion is the same fact
/// [`current_space_is_fullscreen`] answers.
pub fn visible_space_for_window(
    displays: &[DisplayInfo],
    window_spaces: &[SpaceId],
) -> Option<SpaceId> {
    let mut candidates = window_spaces
        .iter()
        .copied()
        .filter(|space| {
            displays.iter().any(|display| {
                display.current_space == Some(*space) && !current_space_is_fullscreen(display)
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    match candidates.as_slice() {
        [] => None,
        [only] => Some(*only),
        many => displays
            .iter()
            .filter(|display| !current_space_is_fullscreen(display))
            .find(|display| display.is_active && shows_any(display, many))
            .and_then(|display| display.current_space)
            .filter(|space| many.contains(space))
            .or_else(|| {
                many.iter().copied().min_by(|left, right| {
                    owning_display_key(displays, *left).cmp(&owning_display_key(displays, *right))
                })
            }),
    }
}

fn owning_display_key(displays: &[DisplayInfo], space: SpaceId) -> DisplayId {
    owner_display(displays, space)
        .map(|display| display.id.clone())
        .unwrap_or_default()
}

/// Whether the Space a display is currently showing is a native fullscreen
/// Space (`SpaceType::FullscreenApp`).
///
/// A display in native full screen only owns that Space, and Spool does not
/// take it over (multi-display spec §6.1–§6.3). `moveContainerToDisplay` must
/// therefore refuse it instead of dropping a tiled container into the full
/// screen picture. The question is only answerable from the display's own
/// Space inventory: a Space the display names as current but does not list
/// has no known kind, which is `false` (not a fullscreen refusal) — the
/// unreadable kind is a different fact from "known to be fullscreen".
///
/// ADR-0032 tension, stated rather than hidden: an unreadable inventory is
/// not "not fullscreen". Refusing on unknown would also refuse every ordinary
/// move while the inventory read is transiently failing, so this predicate
/// keeps the move possible and lets the `Failed` path handle the genuinely
/// unreadable cases (no readable Space, no focused container). A device whose
/// Space inventory is unreadable but whose current Space *is* fullscreen can
/// therefore receive the move; the opaque window it creates is the failure
/// the next reconcile observes, not one this predicate can prevent.
pub fn current_space_is_fullscreen(display: &DisplayInfo) -> bool {
    let Some(current) = display.current_space else {
        return false;
    };
    display.spaces.as_ref().is_some_and(|listed| {
        listed
            .iter()
            .any(|space| space.id == current && space.kind == SpaceType::FullscreenApp)
    })
}

/// The display whose frame overlaps `bounds` the most.
///
/// This is the §2.2 geometry hint, used **only** when live Space membership is
/// unreadable (ADR-0032: unreadable is not the same as nonexistent). Ties break
/// by `DisplayId` so repeated passes make the same choice instead of moving a
/// cross-display window back and forth. Bounds that overlap no display answer
/// `None`.
pub fn geometry_hint_display(
    displays: &[DisplayInfo],
    bounds: Option<Rect>,
) -> Option<&DisplayInfo> {
    let bounds = bounds?;
    displays
        .iter()
        .filter(|display| overlap_area(display.frame, bounds) > 0.0)
        .max_by(|left, right| {
            overlap_area(left.frame, bounds)
                .total_cmp(&overlap_area(right.frame, bounds))
                .then_with(|| right.id.0.cmp(&left.id.0))
        })
}

fn overlap_area(left: Rect, right: Rect) -> f64 {
    let width = (left.origin.x + left.size.width).min(right.origin.x + right.size.width)
        - left.origin.x.max(right.origin.x);
    let height = (left.origin.y + left.size.height).min(right.origin.y + right.size.height)
        - left.origin.y.max(right.origin.y);
    if width > 0.0 && height > 0.0 {
        width * height
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceSwitchOutcome {
    Switched,
    Noop,
    Unsupported,
    Failed,
    /// The switch's readback was cut short because a newer Space-switch
    /// request arrived (ADR-0039 third revision): the gesture was posted —
    /// possibly a zero-step wait toward a target already in flight — and the
    /// readback did not run to its own settle. Neither `Switched` nor
    /// `Failed`; the superseding switch owns the visible outcome and its
    /// delta is computed from this switch's target.
    Superseded,
}

impl SpaceSwitchOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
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
    Superseded,
}

impl SpaceSwitchCommandOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Switched => "switched",
            Self::SwitchedFocusFailed => "switchedFocusFailed",
            Self::Noop => "noop",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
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
            SpaceSwitchOutcome::Superseded => Self::Superseded,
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

    /// A 1000x800 display at `origin_x`, so overlap-based hints are testable.
    /// It lists only the Space it is currently showing, which is enough for
    /// every ownership tier that consults a visible Space.
    fn display_at(id: &str, is_active: bool, current: Option<u64>, origin_x: f64) -> DisplayInfo {
        DisplayInfo {
            frame: Rect::new(origin_x, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(origin_x, 25.0, 1000.0, 750.0),
            ..display_named(
                id,
                is_active,
                current,
                &current.map(|space| [space]).unwrap_or_default(),
            )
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
    fn owner_rule_reports_which_tier_named_the_display() {
        let single = [display_named("only", true, Some(1), &[1, 2])];
        assert_eq!(
            super::owner_display_with_rule(&single, SpaceId(1)).map(|owned| owned.rule),
            Some(super::OwnerRule::Showing)
        );
        assert_eq!(
            super::owner_display_with_rule(&single, SpaceId(2)).map(|owned| owned.rule),
            Some(super::OwnerRule::ListedOnly),
            "a background Space is owned by inventory order, not by showing"
        );

        let shared = [
            display_named("left", false, Some(1), &[1]),
            display_named("right", true, Some(1), &[1]),
        ];
        assert_eq!(
            super::owner_display_with_rule(&shared, SpaceId(1))
                .map(|owned| (owned.display.id.0.as_str(), owned.rule)),
            Some(("right", super::OwnerRule::ActiveShowing)),
            "two displays show the Space, so the active one wins"
        );

        assert!(super::owner_display_with_rule(&[], SpaceId(1)).is_none());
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
    fn visible_space_for_a_window_is_the_only_intersecting_visible_space() {
        let displays = [
            display_at("left", true, Some(1), 0.0),
            display_at("right", false, Some(2), 1000.0),
        ];
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(2)]),
            Some(SpaceId(2)),
            "a window on the inactive display's Space belongs to that Space"
        );
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(1), SpaceId(2)]),
            Some(SpaceId(1)),
            "a transition that reports both Spaces resolves through the active display"
        );
    }

    #[test]
    fn visible_space_for_a_window_is_none_when_no_visible_space_matches() {
        let displays = [
            display_at("left", true, Some(1), 0.0),
            display_at("right", false, Some(2), 1000.0),
        ];
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(5)]),
            None,
            "a window on a background Space has no Visible Space to join"
        );
        assert_eq!(super::visible_space_for_window(&displays, &[]), None);
        assert_eq!(super::visible_space_for_window(&[], &[SpaceId(1)]), None);
    }

    #[test]
    fn visible_space_for_a_window_breaks_a_transition_tie_by_display_id() {
        // Both Spaces are shown, but neither display is active: the winner must
        // still be the same on every pass, so the owning display id decides.
        let displays = [
            display_at("zulu", false, Some(2), 1000.0),
            display_at("alpha", false, Some(1), 0.0),
        ];
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(2), SpaceId(1)]),
            Some(SpaceId(1)),
            "the alpha display owns Space 1; a stable order beats inventory order"
        );
    }

    #[test]
    fn geometry_hint_is_the_display_with_the_largest_overlap() {
        let displays = [
            display_at("left", false, Some(1), 0.0),
            display_at("right", true, Some(2), 1000.0),
        ];
        let mostly_right = Some(Rect::new(900.0, 100.0, 400.0, 300.0));
        assert_eq!(
            super::geometry_hint_display(&displays, mostly_right)
                .map(|display| display.id.0.as_str()),
            Some("right")
        );
        let mostly_left = Some(Rect::new(0.0, 100.0, 400.0, 300.0));
        assert_eq!(
            super::geometry_hint_display(&displays, mostly_left)
                .map(|display| display.id.0.as_str()),
            Some("left")
        );
        assert_eq!(
            super::geometry_hint_display(&displays, None),
            None,
            "no bounds cannot name a display"
        );
        assert_eq!(
            super::geometry_hint_display(&displays, Some(Rect::new(-500.0, 0.0, 10.0, 10.0))),
            None,
            "bounds outside every display are not a hint"
        );
    }

    #[test]
    fn geometry_hint_breaks_an_equal_overlap_tie_by_display_id() {
        let displays = [
            display_at("zulu", false, Some(2), 1000.0),
            display_at("alpha", false, Some(1), 0.0),
        ];
        // Symmetric across the 1000pt boundary: both displays overlap 200x300.
        let straddling = Some(Rect::new(800.0, 50.0, 400.0, 300.0));
        assert_eq!(
            super::geometry_hint_display(&displays, straddling)
                .map(|display| display.id.0.as_str()),
            Some("alpha"),
            "a tie must not depend on inventory order"
        );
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

    #[test]
    fn a_display_showing_a_fullscreen_space_is_recognized() {
        let mut display = display_named("right", false, Some(2), &[1, 2]);
        display.spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: crate::SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: crate::SpaceType::FullscreenApp,
            },
        ]);
        assert!(
            super::current_space_is_fullscreen(&display),
            "the Space the display is showing is the fullscreen one"
        );
    }

    #[test]
    fn a_fullscreen_space_the_display_is_not_showing_is_not_a_refusal() {
        let mut display = display_named("right", false, Some(1), &[1, 2]);
        display.spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: crate::SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: crate::SpaceType::FullscreenApp,
            },
        ]);
        assert!(
            !super::current_space_is_fullscreen(&display),
            "only the currently shown Space decides; a listed fullscreen Space elsewhere does not"
        );
    }

    #[test]
    fn a_display_that_names_a_current_space_it_does_not_list_is_not_fullscreen() {
        let mut display = display_named("right", false, Some(2), &[1]);
        display.spaces = Some(vec![SpaceInfo {
            id: SpaceId(1),
            kind: crate::SpaceType::UserDesktop,
        }]);
        assert!(
            !super::current_space_is_fullscreen(&display),
            "an unknown Space kind is not the same fact as a known fullscreen Space"
        );
        display.spaces = None;
        assert!(
            !super::current_space_is_fullscreen(&display),
            "an unreadable inventory cannot claim fullscreen"
        );
        display.current_space = None;
        assert!(!super::current_space_is_fullscreen(&display));
    }

    /// One display shows its user desktop #1, the other is showing a native
    /// fullscreen Space #2. That is the two-display shape ticket 07 tests.
    fn display_showing_a_fullscreen_space() -> DisplayInfo {
        DisplayInfo {
            current_space: Some(SpaceId(2)),
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(1),
                    kind: crate::SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(2),
                    kind: crate::SpaceType::FullscreenApp,
                },
            ]),
            ..display_named("right", false, Some(2), &[])
        }
    }

    #[test]
    fn a_display_showing_a_fullscreen_space_has_no_managed_space() {
        let fullscreen = display_showing_a_fullscreen_space();
        assert_eq!(
            super::owned_current_space(&fullscreen),
            None,
            "a native fullscreen Space is the system's, not a tiling Space"
        );

        let desktop = display_named("left", true, Some(1), &[1, 2]);
        assert_eq!(
            super::owned_current_space(&desktop),
            Some(SpaceId(1)),
            "an ordinary desktop stays managed"
        );

        let mut unreadable = display_named("left", true, None, &[1]);
        unreadable.current_space = None;
        assert_eq!(
            super::owned_current_space(&unreadable),
            None,
            "no readable current Space names nothing to manage"
        );
    }

    #[test]
    fn a_window_on_a_display_showing_a_fullscreen_space_is_never_adopted() {
        // Display B is the *active* one and shows its fullscreen Space #2.
        // Without the §6.2 exclusion the ownership rule would answer 2 here
        // and a fullscreen window would join a chain.
        let mut fullscreen = display_showing_a_fullscreen_space();
        fullscreen.is_active = true;
        let left = DisplayInfo {
            current_space: Some(SpaceId(1)),
            is_active: false,
            ..display_named("left", false, Some(1), &[1])
        };
        let displays = [left, fullscreen];

        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(2)]),
            None,
            "the only display showing Space 2 is showing it as native fullscreen"
        );
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(1)]),
            Some(SpaceId(1)),
            "the sibling display's user desktop is still adoptable"
        );
        assert_eq!(
            super::visible_space_for_window(&displays, &[SpaceId(1), SpaceId(2)]),
            Some(SpaceId(1)),
            "a transition through the fullscreen Space resolves to the managed one"
        );
    }
}
