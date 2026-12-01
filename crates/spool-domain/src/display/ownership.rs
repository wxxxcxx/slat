use super::types::{DisplayInfo, OwnedDisplay, OwnerRule};
use crate::{DisplayId, Rect, SpaceId, SpaceType};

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
