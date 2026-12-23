use super::types::{DisplayTarget, ResolvedSpaceTarget, SpaceStep, SpaceTarget};
use crate::display::{owner_display, owner_display_for_any};
use crate::{DisplayId, DisplayInfo, FocusDirection, SpaceId};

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
    resolve_space_target_from(displays, focus_display_id, target, None)
}

/// Resolve `target` against `displays`, anchoring relative `Step` targets at
/// `in_flight_origin` (when that Space belongs to the focus display) so rapid
/// `alt+[` / `alt+]` presses chain from the in-flight target instead of the
/// stale pre-transition `current_space`.
pub fn resolve_space_target_from(
    displays: &[DisplayInfo],
    focus_display_id: &DisplayId,
    target: &SpaceTarget,
    in_flight_origin: Option<SpaceId>,
) -> Option<ResolvedSpaceTarget> {
    match target {
        SpaceTarget::Step(step) | SpaceTarget::StepWrap(step) => {
            let wrap = matches!(target, SpaceTarget::StepWrap(_));
            let display = displays
                .iter()
                .find(|display| &display.id == focus_display_id)
                .or_else(|| active_display(displays))?;
            let origin = in_flight_origin
                .filter(|space| {
                    display
                        .spaces
                        .as_ref()
                        .is_some_and(|spaces| spaces.iter().any(|s| s.id == *space))
                })
                .or(display.current_space)?;
            let space = adjacent_space_with_wrap(display, origin, *step, wrap).unwrap_or(origin);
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
    adjacent_space_with_wrap(display, current, step, true)
}

/// The Space one step away from `current` in this display's own Space order.
/// When `wrap` is `false`, stepping past the first or last Space returns `None`
/// instead of wrapping around.
pub fn adjacent_space_with_wrap(
    display: &DisplayInfo,
    current: SpaceId,
    step: SpaceStep,
    wrap: bool,
) -> Option<SpaceId> {
    let spaces = display.spaces.as_ref()?;
    let current_index = spaces.iter().position(|space| space.id == current)?;
    if !wrap {
        let next_index = match step {
            SpaceStep::Next => current_index.checked_add(1)?,
            SpaceStep::Prev => current_index.checked_sub(1)?,
        };
        let candidate = spaces.get(next_index)?;
        return (candidate.id != current).then_some(candidate.id);
    }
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

/// The 1-based position plus the length of `space` inside this display's own
/// Space strip.
///
/// The Toast's `3 / 4` hint reads this pair (`.scratch/toast/spec.md`). The
/// strip is the display's raw order — the same list `adjacent_space` steps
/// through and `space_at_index` (`alt+1..9`) resolves against — so the hint
/// never splices several displays into one sequence (GLOSSARY.md "Space
/// Strip"). `None` when the display has no readable Space list or does not
/// list the Space.
pub fn space_strip_ordinal(display: &DisplayInfo, space: SpaceId) -> Option<(usize, usize)> {
    let spaces = display.spaces.as_ref()?;
    let index = spaces.iter().position(|listed| listed.id == space)?;
    Some((index + 1, spaces.len()))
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
