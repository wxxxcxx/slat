//! Pure Space and display target resolution shared by daemon commands.

use crate::display::{owner_display, owner_display_for_any};
use crate::{DisplayId, DisplayInfo, FocusDirection, SpaceId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpaceStep {
    Next,
    Prev,
}

impl SpaceStep {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "next" => Some(Self::Next),
            "prev" => Some(Self::Prev),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Prev => "prev",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SpaceTarget {
    Step(SpaceStep),
    Id(SpaceId),
    /// The display's own Nth Space, 1-based. Unlike `Id`, this is an ordinal in
    /// the display's Space order, not a macOS Space identifier.
    Index(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DisplayTarget {
    Direction(FocusDirection),
    Id(DisplayId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSpaceTarget {
    pub display: DisplayInfo,
    pub space: SpaceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayFocusOutcome {
    Focused,
    Noop,
    NoNeighbour,
    Failed,
}

impl DisplayFocusOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Focused => "focused",
            Self::Noop => "noop",
            Self::NoNeighbour => "noNeighbour",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerMoveOutcome {
    Moved,
    MovedFollowFailed,
    Noop,
    NoFocusedContainer,
    NoNeighbour,
    RequiresTilingContainer,
    /// The target display is showing a native fullscreen Space, so the move
    /// is refused before any write (multi-display spec §6.3, Q11). Ticket 07
    /// reuses this name for the fullscreen-and-multi-display case.
    TargetSpaceFullscreen,
    Unsupported,
    Failed,
    Partial,
}

impl ContainerMoveOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::MovedFollowFailed => "movedFollowFailed",
            Self::Noop => "noop",
            Self::NoFocusedContainer => "noFocusedContainer",
            Self::NoNeighbour => "noNeighbour",
            Self::RequiresTilingContainer => "requiresTilingContainer",
            Self::TargetSpaceFullscreen => "targetSpaceFullscreen",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Partial => "partial",
        }
    }
}

pub fn active_display(displays: &[DisplayInfo]) -> Option<&DisplayInfo> {
    displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
}

/// The display that owns keyboard focus, in the fixed order spec §3.5 names
/// (ticket 04):
///
/// 1. the display showing the focused window's live Space,
/// 2. the display the daemon last focused,
/// 3. the system's active display,
/// 4. the first display in the inventory.
///
/// A remembered display only answers while it is still in the inventory; a
/// display that was unplugged must not win over the live active display. The
/// last tier is the inventory head, never "the main display": no display flag
/// other than `is_active` may stand in for the active display.
pub fn focus_display<'a>(
    displays: &'a [DisplayInfo],
    focused_window_spaces: Option<&[SpaceId]>,
    remembered_display: Option<&DisplayId>,
) -> Option<&'a DisplayInfo> {
    focused_window_spaces
        .and_then(|spaces| {
            // The ownership rule names a display even for a Space nobody is
            // showing; naming the focus display additionally needs a display
            // that is showing one of the focused window's Spaces, so a window
            // parked in a background Space does not move the focus display.
            owner_display_for_any(displays, spaces).filter(|display| {
                display
                    .current_space
                    .is_some_and(|space| spaces.contains(&space))
            })
        })
        .or_else(|| {
            remembered_display
                .and_then(|display_id| displays.iter().find(|display| &display.id == display_id))
        })
        .or_else(|| active_display(displays))
}

pub fn resolve_space_target(
    displays: &[DisplayInfo],
    focus_display_id: &DisplayId,
    target: &SpaceTarget,
) -> Option<ResolvedSpaceTarget> {
    match target {
        SpaceTarget::Step(step) => {
            let display = displays
                .iter()
                .find(|display| &display.id == focus_display_id)
                .or_else(|| active_display(displays))?;
            let current = display.current_space?;
            let space = adjacent_space(display, current, *step).unwrap_or(current);
            Some(ResolvedSpaceTarget {
                display: display.clone(),
                space,
            })
        }
        SpaceTarget::Id(space) => {
            let display = owner_display(displays, *space)?;
            Some(ResolvedSpaceTarget {
                display: display.clone(),
                space: *space,
            })
        }
        SpaceTarget::Index(index) => {
            let display = displays
                .iter()
                .find(|display| &display.id == focus_display_id)
                .or_else(|| active_display(displays))?;
            let space = space_at_index(display, *index)?;
            Some(ResolvedSpaceTarget {
                display: display.clone(),
                space,
            })
        }
    }
}

pub fn resolve_display_target(
    displays: &[DisplayInfo],
    focus_display_id: &DisplayId,
    target: &DisplayTarget,
) -> Option<DisplayInfo> {
    match target {
        DisplayTarget::Direction(direction) => {
            adjacent_display(displays, focus_display_id, *direction).cloned()
        }
        DisplayTarget::Id(display_id) => displays
            .iter()
            .find(|display| &display.id == display_id)
            .cloned(),
    }
}

/// The Space one step away from `current` in this display's own Space order.
///
/// Every Space the display reports is a step: user desktops and fullscreen
/// Spaces interleave in the same strip, exactly like the system's own
/// "move left/right a space" shortcut. Stepping must therefore use the raw
/// order, including wrapping across the strip boundary. A display that lists
/// only the current Space has no neighbour.
pub fn adjacent_space(display: &DisplayInfo, current: SpaceId, step: SpaceStep) -> Option<SpaceId> {
    let spaces = display.spaces.as_ref()?;
    let current_index = spaces.iter().position(|space| space.id == current)?;
    for offset in 1..=spaces.len() {
        let index = match step {
            SpaceStep::Next => (current_index + offset) % spaces.len(),
            SpaceStep::Prev => {
                (current_index + spaces.len() - offset % spaces.len()) % spaces.len()
            }
        };
        let candidate = spaces[index];
        if candidate.id != current {
            return Some(candidate.id);
        }
    }
    None
}

/// The Space at the 1-based `index` in this display's own Space order.
///
/// The order is the display's raw order — the same list `adjacent_space` steps
/// through and the Skylight gesture delta is computed from. `None` means the
/// display has no Space list or fewer than `index` Spaces.
pub fn space_at_index(display: &DisplayInfo, index: usize) -> Option<SpaceId> {
    let spaces = display.spaces.as_ref()?;
    spaces.get(index.checked_sub(1)?).map(|space| space.id)
}

pub fn adjacent_display<'a>(
    displays: &'a [DisplayInfo],
    current: &DisplayId,
    direction: FocusDirection,
) -> Option<&'a DisplayInfo> {
    let current = displays.iter().find(|display| &display.id == current)?;
    displays
        .iter()
        .filter(|candidate| candidate.id != current.id)
        .filter_map(|candidate| {
            directional_gap(current, candidate, direction).map(|distance| (distance, candidate))
        })
        .min_by(|(distance_a, display_a), (distance_b, display_b)| {
            distance_a
                .total_cmp(distance_b)
                .then_with(|| display_a.id.cmp(&display_b.id))
        })
        .map(|(_, display)| display)
}

fn directional_gap(
    current: &DisplayInfo,
    candidate: &DisplayInfo,
    direction: FocusDirection,
) -> Option<f64> {
    let current_left = current.frame.origin.x;
    let current_right = current.frame.origin.x + current.frame.size.width;
    let current_top = current.frame.origin.y;
    let current_bottom = current.frame.origin.y + current.frame.size.height;
    let candidate_left = candidate.frame.origin.x;
    let candidate_right = candidate.frame.origin.x + candidate.frame.size.width;
    let candidate_top = candidate.frame.origin.y;
    let candidate_bottom = candidate.frame.origin.y + candidate.frame.size.height;
    let horizontal_overlap =
        current_bottom.min(candidate_bottom) - current_top.max(candidate_top) > 0.0;
    let vertical_overlap =
        current_right.min(candidate_right) - current_left.max(candidate_left) > 0.0;

    match direction {
        FocusDirection::Left if horizontal_overlap && candidate_right <= current_left => {
            Some(current_left - candidate_right)
        }
        FocusDirection::Right if horizontal_overlap && candidate_left >= current_right => {
            Some(candidate_left - current_right)
        }
        FocusDirection::Up if vertical_overlap && candidate_bottom <= current_top => {
            Some(current_top - candidate_bottom)
        }
        FocusDirection::Down if vertical_overlap && candidate_top >= current_bottom => {
            Some(candidate_top - current_bottom)
        }
        FocusDirection::Left
        | FocusDirection::Right
        | FocusDirection::Up
        | FocusDirection::Down => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContainerMoveOutcome, DisplayTarget, SpaceStep, SpaceTarget, adjacent_display,
        adjacent_space, focus_display, resolve_display_target, resolve_space_target,
        space_at_index,
    };
    use crate::display::owner_display;
    use crate::{DisplayId, DisplayInfo, FocusDirection, Rect, SpaceId, SpaceInfo, SpaceType};

    fn display(id: &str, x: f64, width: f64, spaces: Vec<SpaceInfo>) -> DisplayInfo {
        let current_space = spaces.first().map(|space| space.id);
        DisplayInfo {
            id: DisplayId(id.into()),
            frame: Rect::new(x, 0.0, width, 900.0),
            visible_frame: Rect::new(x, 25.0, width, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(spaces),
            current_space,
            name: id.into(),
            is_active: id == "main",
        }
    }

    fn space(id: u64, kind: SpaceType) -> SpaceInfo {
        SpaceInfo {
            id: SpaceId(id),
            kind,
        }
    }

    #[test]
    fn space_target_resolution_uses_the_owner_display() {
        // Two displays list Space 1 but only `right` shows it, so a command
        // naming that Space goes to the display the user is looking at.
        let mut displays = vec![
            display(
                "main",
                0.0,
                1000.0,
                vec![
                    space(1, SpaceType::UserDesktop),
                    space(2, SpaceType::UserDesktop),
                ],
            ),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(1, SpaceType::UserDesktop)],
            ),
        ];
        displays[0].current_space = Some(SpaceId(2));
        let resolved = resolve_space_target(
            &displays,
            &DisplayId("main".into()),
            &SpaceTarget::Id(SpaceId(1)),
        )
        .unwrap();
        assert_eq!(resolved.display.id, DisplayId("right".into()));
        assert_eq!(
            owner_display(&displays, SpaceId(1)).map(|display| display.id.clone()),
            Some(DisplayId("right".into()))
        );
    }

    #[test]
    fn display_move_rejection_has_a_distinct_rpc_outcome() {
        assert_eq!(
            ContainerMoveOutcome::RequiresTilingContainer.as_str(),
            "requiresTilingContainer"
        );
        // The fullscreen-target refusal (multi-display spec §6.3) is its own
        // wire name so ticket 07 can reuse it and the CLI/RPC can tell it
        // apart from a generic failure.
        assert_eq!(
            ContainerMoveOutcome::TargetSpaceFullscreen.as_str(),
            "targetSpaceFullscreen"
        );
    }

    #[test]
    fn relative_space_steps_through_every_entry_in_the_display_order() {
        // macOS 27 reported [1, 3987, 3794] with 3794 a fullscreen Space.
        // next/prev must step to the adjacent entry and wrap at the strip
        // boundary; skipping the fullscreen Space sent both directions to the
        // same neighbour.
        let mut display = display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(3987, SpaceType::UserDesktop),
                space(3794, SpaceType::FullscreenApp),
            ],
        );
        for (current, expected_next, expected_prev) in [
            (SpaceId(1), SpaceId(3987), SpaceId(3794)),
            (SpaceId(3987), SpaceId(3794), SpaceId(1)),
            (SpaceId(3794), SpaceId(1), SpaceId(3987)),
        ] {
            display.current_space = Some(current);
            assert_eq!(
                adjacent_space(&display, current, SpaceStep::Next),
                Some(expected_next),
                "next from {current:?}"
            );
            assert_eq!(
                adjacent_space(&display, current, SpaceStep::Prev),
                Some(expected_prev),
                "prev from {current:?}"
            );
            assert_eq!(
                resolve_space_target(
                    &[display.clone()],
                    &DisplayId("main".into()),
                    &SpaceTarget::Step(SpaceStep::Next)
                )
                .map(|resolved| resolved.space),
                Some(expected_next),
                "resolved next from {current:?}"
            );
        }
    }

    #[test]
    fn relative_space_wraps_across_two_spaces() {
        let mut display = display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(2, SpaceType::FullscreenApp),
            ],
        );
        display.current_space = Some(SpaceId(1));
        assert_eq!(
            adjacent_space(&display, SpaceId(1), SpaceStep::Next),
            Some(SpaceId(2))
        );
        assert_eq!(
            adjacent_space(&display, SpaceId(1), SpaceStep::Prev),
            Some(SpaceId(2))
        );
        display.current_space = Some(SpaceId(2));
        assert_eq!(
            adjacent_space(&display, SpaceId(2), SpaceStep::Next),
            Some(SpaceId(1))
        );
        assert_eq!(
            adjacent_space(&display, SpaceId(2), SpaceStep::Prev),
            Some(SpaceId(1))
        );
    }

    #[test]
    fn relative_space_has_no_neighbour_when_the_target_is_not_in_the_order() {
        let display = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
        assert_eq!(adjacent_space(&display, SpaceId(1), SpaceStep::Next), None);
        assert_eq!(adjacent_space(&display, SpaceId(99), SpaceStep::Next), None);
        let resolved = resolve_space_target(
            &[display],
            &DisplayId("main".into()),
            &SpaceTarget::Step(SpaceStep::Next),
        )
        .unwrap();
        assert_eq!(resolved.space, SpaceId(1));
    }

    #[test]
    fn relative_space_target_reaches_a_lone_fullscreen_neighbour() {
        // A fullscreen Space is a real step even when no other user desktop
        // follows it; the old type filter made this a silent no-op.
        let displays = vec![display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(2, SpaceType::FullscreenApp),
            ],
        )];
        let resolved = resolve_space_target(
            &displays,
            &DisplayId("main".into()),
            &SpaceTarget::Step(SpaceStep::Next),
        )
        .unwrap();
        assert_eq!(resolved.space, SpaceId(2));
    }

    #[test]
    fn exact_space_resolves_its_owning_display() {
        let displays = vec![
            display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(9, SpaceType::UserDesktop)],
            ),
        ];
        let resolved = resolve_space_target(
            &displays,
            &DisplayId("main".into()),
            &SpaceTarget::Id(SpaceId(9)),
        )
        .unwrap();
        assert_eq!(resolved.display.id, DisplayId("right".into()));
        assert_eq!(resolved.space, SpaceId(9));
        assert_eq!(
            owner_display(&displays, SpaceId(9)).unwrap().id,
            DisplayId("right".into())
        );
    }

    #[test]
    fn space_index_takes_the_nth_entry_in_the_display_order() {
        // Same raw strip as the gesture delta: user desktops and fullscreen
        // Spaces interleave, so index 3 is the fullscreen Space, not "id 3".
        let displays = vec![display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(3987, SpaceType::UserDesktop),
                space(3794, SpaceType::FullscreenApp),
            ],
        )];
        let focus = DisplayId("main".into());
        for (index, expected) in [(1, 1), (2, 3987), (3, 3794)] {
            let resolved =
                resolve_space_target(&displays, &focus, &SpaceTarget::Index(index)).unwrap();
            assert_eq!(resolved.space, SpaceId(expected), "index {index}");
            assert_eq!(resolved.display.id, focus);
        }
        assert_eq!(space_at_index(&displays[0], 2), Some(SpaceId(3987)));
        assert_eq!(space_at_index(&displays[0], 0), None);
        // Out of range fails instead of clamping to the nearest Space.
        for out_of_range in [0, 4, 9] {
            assert_eq!(
                resolve_space_target(&displays, &focus, &SpaceTarget::Index(out_of_range)),
                None,
                "index {out_of_range}"
            );
        }
    }

    #[test]
    fn space_index_uses_the_focused_displays_own_order() {
        // The displays interleave their Space ids, so the same index lands on a
        // different Space per display.
        let displays = vec![
            display(
                "main",
                0.0,
                1000.0,
                vec![
                    space(1, SpaceType::UserDesktop),
                    space(2, SpaceType::UserDesktop),
                ],
            ),
            display(
                "right",
                1000.0,
                800.0,
                vec![
                    space(9, SpaceType::UserDesktop),
                    space(7, SpaceType::UserDesktop),
                ],
            ),
            display(
                "third",
                1800.0,
                800.0,
                vec![space(5, SpaceType::UserDesktop)],
            ),
        ];
        let main =
            resolve_space_target(&displays, &DisplayId("main".into()), &SpaceTarget::Index(2))
                .unwrap();
        let right = resolve_space_target(
            &displays,
            &DisplayId("right".into()),
            &SpaceTarget::Index(2),
        )
        .unwrap();
        assert_eq!(
            (main.display.id.0.as_str(), main.space),
            ("main", SpaceId(2))
        );
        assert_eq!(
            (right.display.id.0.as_str(), right.space),
            ("right", SpaceId(7))
        );
        // A display with only one Space rejects an index the others accept.
        assert_eq!(
            resolve_space_target(
                &displays,
                &DisplayId("third".into()),
                &SpaceTarget::Index(2)
            ),
            None
        );
        assert_eq!(
            resolve_space_target(
                &displays,
                &DisplayId("third".into()),
                &SpaceTarget::Index(1)
            )
            .map(|resolved| resolved.space),
            Some(SpaceId(5))
        );
    }

    #[test]
    fn space_index_has_no_target_without_a_readable_space_list() {
        let mut unknown = display("main", 0.0, 1000.0, vec![]);
        unknown.spaces = None;
        assert_eq!(space_at_index(&unknown, 1), None);
        assert_eq!(
            resolve_space_target(
                &[unknown],
                &DisplayId("main".into()),
                &SpaceTarget::Index(1)
            ),
            None
        );
    }

    #[test]
    fn adjacent_display_requires_projection_overlap() {
        let displays = vec![
            display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(2, SpaceType::UserDesktop)],
            ),
            display(
                "corner",
                1000.0,
                800.0,
                vec![space(3, SpaceType::UserDesktop)],
            ),
        ];
        let mut corner = displays[2].clone();
        corner.frame.origin.y = 900.0;
        let mut displays = displays;
        displays[2] = corner;
        assert_eq!(
            adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
                .unwrap()
                .id,
            DisplayId("right".into())
        );
        assert_eq!(
            adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Up),
            None
        );
    }

    /// Spec §3.2: the directional neighbour is the display with the smallest
    /// gap among those whose projection overlaps; identical gaps are broken by
    /// `DisplayId`, so a direction never depends on inventory order.
    #[test]
    fn adjacent_display_takes_the_nearest_gap_and_breaks_ties_by_display_id() {
        let main = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
        let near = display(
            "alpha",
            1300.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        );
        let far = display(
            "bravo",
            1600.0,
            800.0,
            vec![space(3, SpaceType::UserDesktop)],
        );
        let mut displays = vec![main.clone(), far, near];
        assert_eq!(
            adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
                .unwrap()
                .id,
            DisplayId("alpha".into()),
            "the nearest gap wins regardless of inventory order"
        );

        // Same gap on both sides of the tie: inventory order must not decide.
        let tie_beta = display(
            "beta",
            1300.0,
            800.0,
            vec![space(4, SpaceType::UserDesktop)],
        );
        let tie_alpha = display(
            "alpha",
            1300.0,
            800.0,
            vec![space(5, SpaceType::UserDesktop)],
        );
        displays = vec![main, tie_beta, tie_alpha];
        assert_eq!(
            adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
                .unwrap()
                .id,
            DisplayId("alpha".into()),
            "equal gaps are broken by DisplayId, not by list position"
        );
    }

    #[test]
    fn focus_display_prefers_the_display_owning_focused_window_space() {
        let displays = vec![
            display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(2, SpaceType::UserDesktop)],
            ),
        ];
        assert_eq!(
            focus_display(&displays, Some(&[SpaceId(2)]), None)
                .unwrap()
                .id,
            DisplayId("right".into())
        );
        assert_eq!(
            focus_display(&displays, None, None).unwrap().id,
            DisplayId("main".into())
        );
    }

    /// Spec §3.5, tier by tier: the focused window's Space wins over the
    /// remembered display, the remembered display wins over the active one,
    /// and the inventory head is the last resort — never "the main display".
    #[test]
    fn focus_display_follows_the_fixed_chain() {
        let (left, right) = (DisplayId("left".into()), DisplayId("right".into()));
        let mut displays = vec![
            display("left", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(2, SpaceType::UserDesktop)],
            ),
        ];
        displays[0].is_active = true;
        let remembered_right = right.clone();

        // Tier 1 beats tiers 2–4.
        assert_eq!(
            focus_display(&displays, Some(&[SpaceId(2)]), Some(&remembered_right))
                .unwrap()
                .id,
            right
        );

        // Tier 2: no readable focused-window Space, but a remembered display
        // still in the inventory.
        assert_eq!(
            focus_display(&displays, None, Some(&remembered_right))
                .unwrap()
                .id,
            right
        );

        // A remembered display that is no longer connected does not answer.
        assert_eq!(
            focus_display(&displays, None, Some(&DisplayId("gone".into())))
                .unwrap()
                .id,
            left,
            "an unplugged remembered display must not win over the active one"
        );

        // Tier 3: no remembered display at all → the active display.
        displays[1].is_active = true;
        displays[0].is_active = false;
        assert_eq!(
            focus_display(&displays, None, None).unwrap().id,
            right,
            "the active display answers, not the inventory head"
        );

        // Tier 4: no display reports itself active → the inventory head.
        displays[1].is_active = false;
        assert_eq!(
            focus_display(&displays, None, None).unwrap().id,
            left,
            "the inventory head is the last tier"
        );
    }

    /// The focused window's Space only names the focus display while a display
    /// is showing it. A window parked in a background Space falls through to
    /// the next tier instead of claiming a display it is not visible on.
    #[test]
    fn focus_display_skips_a_focused_space_nobody_is_showing() {
        let mut displays = vec![
            display(
                "left",
                0.0,
                1000.0,
                vec![
                    space(1, SpaceType::UserDesktop),
                    space(9, SpaceType::UserDesktop),
                ],
            ),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(2, SpaceType::UserDesktop)],
            ),
        ];
        // `right` is the active display. Space 9 is listed by `left`
        // (so ownership would name `left`) while `current_space` is Space 1,
        // so nobody is showing it and tier 1 must not name `left`.
        displays[0].is_active = false;
        displays[1].is_active = true;
        assert_eq!(
            focus_display(&displays, Some(&[SpaceId(9)]), None)
                .unwrap()
                .id,
            DisplayId("right".into()),
            "an unshown focused Space falls through to the active display"
        );
        assert_eq!(
            focus_display(
                &displays,
                Some(&[SpaceId(9)]),
                Some(&DisplayId("left".into()))
            )
            .unwrap()
            .id,
            DisplayId("left".into()),
            "with a remembered display the chain stops there before the active one"
        );
    }

    #[test]
    fn display_targets_keep_id_and_direction_distinct() {
        let displays = vec![
            display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
            display(
                "right",
                1000.0,
                800.0,
                vec![space(2, SpaceType::UserDesktop)],
            ),
        ];
        assert_eq!(
            resolve_display_target(
                &displays,
                &DisplayId("main".into()),
                &DisplayTarget::Direction(FocusDirection::Right)
            )
            .unwrap()
            .id,
            DisplayId("right".into())
        );
        assert_eq!(
            resolve_display_target(
                &displays,
                &DisplayId("main".into()),
                &DisplayTarget::Id(DisplayId("right".into()))
            )
            .unwrap()
            .id,
            DisplayId("right".into())
        );
    }
}
