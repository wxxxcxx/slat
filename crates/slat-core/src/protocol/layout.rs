//! Pure Spine Tree slot-rectangle computation, directional neighbour lookup,
//! and focused-share ratio math for `CoreMachine`.

use crate::{
    DEFAULT_RATIO_PRESETS, DEFAULT_RATIO_STEP, FocusDirection, FocusWrapping, LayoutPadding,
    LogicalWindowId, RATIO_SHARE_MAX, RATIO_SHARE_MIN, Rect, Size, SizeConstraints, SlotProfile,
    WindowChain,
};

/// Default per-container inner padding (points on every side).
pub const DEFAULT_CONTAINER_PADDING: f64 = 6.0;

const RATIO_PRESET_EPSILON: f64 = 1e-9;

/// How many points a slot may fall below a known minimum before the window is
/// considered unable to fit the slot at all.
pub const MINIMUM_SIZE_SHRINK_SLACK: f64 = 8.0;
const MAX_CONSTRAINT_SENTINEL: f64 = 50_000.0;

/// Compute the attained placement frame for a container slot from binding
/// size constraints. This is the pure containment calculation (formerly the
/// domain `evaluate_window_state` geometry) without any presentation-state
/// vocabulary:
///
/// - slot size above a known maximum: clamp that axis to the maximum and
///   centre it within the slot;
/// - slot size slightly below a known minimum (within
///   [`MINIMUM_SIZE_SHRINK_SLACK`]): use the minimum size and centre the
///   overhang;
/// - slot size clearly below a known minimum on either axis: return the slot
///   frame unchanged (the platform chooses its own carrier there);
/// - unknown bounds (`None`): that axis keeps the slot size;
/// - single-axis constraint: only the constrained axis is clamped/centred.
pub fn compute_placement(slot: Rect, constraints: SizeConstraints) -> Rect {
    let min = constraints.min;
    let max_size = constraints.max.map(clean_max_size);
    let min_width = min.map(|m| m.width).unwrap_or(0.0);
    let min_height = min.map(|m| m.height).unwrap_or(0.0);
    let width = slot.size.width;
    let height = slot.size.height;

    let beyond_min_width = min_width > 0.0 && width < min_width - MINIMUM_SIZE_SHRINK_SLACK;
    let beyond_min_height = min_height > 0.0 && height < min_height - MINIMUM_SIZE_SHRINK_SLACK;
    if beyond_min_width || beyond_min_height {
        return slot;
    }

    let below_min_width = min_width > 0.0 && width < min_width;
    let below_min_height = min_height > 0.0 && height < min_height;
    let max_width = max_size.map(|m| m.width);
    let max_height = max_size.map(|m| m.height);
    let over_max_width = max_width.is_some_and(|maximum| width > maximum);
    let over_max_height = max_height.is_some_and(|maximum| height > maximum);
    if !(over_max_width || over_max_height || below_min_width || below_min_height) {
        return slot;
    }

    let target_width = if over_max_width {
        max_width.unwrap_or(width)
    } else if below_min_width {
        min_width
    } else {
        width
    };
    let target_height = if over_max_height {
        max_height.unwrap_or(height)
    } else if below_min_height {
        min_height
    } else {
        height
    };
    Rect::new(
        slot.origin.x + (width - target_width) / 2.0,
        slot.origin.y + (height - target_height) / 2.0,
        target_width,
        target_height,
    )
}

fn clean_max_size(size: Size) -> Size {
    let width = if size.width > 0.0 && size.width < MAX_CONSTRAINT_SENTINEL {
        size.width
    } else {
        f64::INFINITY
    };
    let height = if size.height > 0.0 && size.height < MAX_CONSTRAINT_SENTINEL {
        size.height
    } else {
        f64::INFINITY
    };
    Size::new(width, height)
}

/// Pure core layout parameters used to compute slot rectangles and ratio
/// adjustments.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreLayoutParams {
    pub space_padding: LayoutPadding,
    pub container_padding: f64,
    pub ratio_presets: Vec<f64>,
    pub ratio_step: f64,
    pub focus_wrapping: FocusWrapping,
    pub warp_pointer_on_focus: bool,
}

impl Default for CoreLayoutParams {
    fn default() -> Self {
        Self {
            space_padding: LayoutPadding::default(),
            container_padding: DEFAULT_CONTAINER_PADDING,
            ratio_presets: DEFAULT_RATIO_PRESETS.to_vec(),
            ratio_step: DEFAULT_RATIO_STEP,
            focus_wrapping: FocusWrapping::Off,
            warp_pointer_on_focus: false,
        }
    }
}

/// Computes the usable (window) rectangle for every window in `chain` by
/// projecting the alternating horizontal/vertical Spine Tree over
/// `visible_frame`.
///
/// The geometry matches `ContainerTree::compute_layout`:
/// 1. Inset `visible_frame` by `params.space_padding`.
/// 2. Split each slot `k` (`0..len - 1`) horizontally (even `k`) or vertically
///    (odd `k`) using `profile.ratio(k)` for child 0 and `1 - ratio` for the
///    remaining subtree.
/// 3. Inset every leaf container rectangle by `params.container_padding`.
pub fn compute_slot_rects(
    chain: &WindowChain,
    profile: &SlotProfile,
    visible_frame: Rect,
    params: &CoreLayoutParams,
) -> Vec<(LogicalWindowId, Rect)> {
    let windows = chain.window_ids();
    if windows.is_empty() {
        return Vec::new();
    }

    let mut remaining = params.space_padding.inset(visible_frame);
    let mut placements = Vec::with_capacity(windows.len());
    let last_slot = windows.len() - 1;

    for (slot, window_id) in windows.into_iter().enumerate() {
        if slot == last_slot {
            placements.push((
                window_id,
                inset_uniform(remaining, params.container_padding),
            ));
            break;
        }
        let [w0, w1] = profile.tree_weights(slot);
        let sum = w0 + w1;
        let first_share = w0 / sum;
        let second_share = w1 / sum;
        let (slot_container, next_remaining) = if slot.is_multiple_of(2) {
            let first_width = remaining.size.width * first_share;
            let second_width = remaining.size.width * second_share;
            (
                Rect::new(
                    remaining.origin.x,
                    remaining.origin.y,
                    first_width,
                    remaining.size.height,
                ),
                Rect::new(
                    remaining.origin.x + first_width,
                    remaining.origin.y,
                    second_width,
                    remaining.size.height,
                ),
            )
        } else {
            let first_height = remaining.size.height * first_share;
            let second_height = remaining.size.height * second_share;
            (
                Rect::new(
                    remaining.origin.x,
                    remaining.origin.y,
                    remaining.size.width,
                    first_height,
                ),
                Rect::new(
                    remaining.origin.x,
                    remaining.origin.y + first_height,
                    remaining.size.width,
                    second_height,
                ),
            )
        };
        placements.push((
            window_id,
            inset_uniform(slot_container, params.container_padding),
        ));
        remaining = next_remaining;
    }

    placements
}

/// Resolves the non-wrapping directional neighbour of `window_id` in the
/// Spine Tree projection of `chain` (used by `Swap`).
pub fn directional_chain_neighbour(
    chain: &WindowChain,
    window_id: LogicalWindowId,
    direction: FocusDirection,
) -> Option<LogicalWindowId> {
    directional_chain_neighbour_with_wrapping(chain, window_id, direction, FocusWrapping::Off)
}

/// Resolves the directional neighbour of `window_id` in the Spine Tree
/// projection of `chain` under `wrapping`, matching `ContainerTree::get_tree_next`.
pub fn directional_chain_neighbour_with_wrapping(
    chain: &WindowChain,
    window_id: LogicalWindowId,
    direction: FocusDirection,
    wrapping: FocusWrapping,
) -> Option<LogicalWindowId> {
    let index = chain.position(window_id)?;
    let len = chain.len();
    if len < 2 {
        return None;
    }
    let want_horizontal = matches!(direction, FocusDirection::Left | FocusDirection::Right);
    let innermost_split = index.min(len - 2);
    let mut first_wrap = None;

    for split in (0..=innermost_split).rev() {
        let is_horizontal = split.is_multiple_of(2);
        if is_horizontal != want_horizontal {
            continue;
        }
        let in_first_child = index == split;
        let sibling = if direction.is_before() {
            if !in_first_child { Some(split) } else { None }
        } else if in_first_child {
            Some(split + 1)
        } else {
            None
        };
        if let Some(target_index) = sibling {
            return chain
                .entries()
                .get(target_index)
                .map(|entry| entry.window_id);
        }
        let wrap_index = if direction.is_before() {
            split + 1
        } else {
            split
        };
        match wrapping {
            FocusWrapping::Force => {
                return chain.entries().get(wrap_index).map(|entry| entry.window_id);
            }
            FocusWrapping::On | FocusWrapping::Workspace => {
                if first_wrap.is_none() {
                    first_wrap = Some(wrap_index);
                }
            }
            FocusWrapping::Off => {}
        }
    }

    match wrapping {
        FocusWrapping::On | FocusWrapping::Workspace => first_wrap
            .and_then(|target_index| chain.entries().get(target_index))
            .map(|entry| entry.window_id),
        FocusWrapping::Off | FocusWrapping::Force => None,
    }
}

/// Returns `(slot, focus_is_second)` for the innermost Spine Tree split
/// containing `window_id`, or `None` when the chain has fewer than 2 windows.
pub fn focused_ratio_slot(
    chain: &WindowChain,
    window_id: LogicalWindowId,
) -> Option<(usize, bool)> {
    let index = chain.position(window_id)?;
    let last = chain.len().checked_sub(1)?;
    if index == last {
        last.checked_sub(1).map(|slot| (slot, true))
    } else {
        Some((index, false))
    }
}

/// Converts a stored first-child slot ratio to the focused window's own share.
pub const fn focused_share(ratio: f64, focus_is_second: bool) -> f64 {
    if focus_is_second { 1.0 - ratio } else { ratio }
}

/// Computes the next target focused share for a ratio shortcut.
pub fn next_focused_share(
    share: f64,
    action: super::LayoutRatioAction,
    params: &CoreLayoutParams,
) -> f64 {
    match action {
        super::LayoutRatioAction::Cycle => next_ratio_preset(share, &params.ratio_presets),
        super::LayoutRatioAction::Grow => {
            (share + params.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
        }
        super::LayoutRatioAction::Shrink => {
            (share - params.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
        }
    }
}

fn next_ratio_preset(share: f64, presets: &[f64]) -> f64 {
    presets
        .iter()
        .copied()
        .find(|preset| *preset > share + RATIO_PRESET_EPSILON)
        .or_else(|| presets.first().copied())
        .unwrap_or(share)
}

fn inset_uniform(rect: Rect, padding: f64) -> Rect {
    if padding <= 0.0 {
        return rect;
    }
    Rect::new(
        rect.origin.x + padding,
        rect.origin.y + padding,
        (rect.size.width - padding * 2.0).max(0.0),
        (rect.size.height - padding * 2.0).max(0.0),
    )
}

#[cfg(test)]
mod placement_tests {
    use super::compute_placement;
    use crate::{Rect, Size, SizeConstraints};

    fn slot() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 800.0)
    }

    #[test]
    fn max_constraint_clamps_and_centres_within_slot() {
        let constraints = SizeConstraints {
            min: None,
            max: Some(Size::new(400.0, 800.0)),
        };
        assert_eq!(
            compute_placement(slot(), constraints),
            Rect::new(300.0, 0.0, 400.0, 800.0)
        );
    }

    #[test]
    fn min_larger_than_slot_returns_slot_frame() {
        let constraints = SizeConstraints {
            min: Some(Size::new(1200.0, 900.0)),
            max: None,
        };
        assert_eq!(compute_placement(slot(), constraints), slot());
    }

    #[test]
    fn slot_within_shrink_slack_centres_min_overhang() {
        let constraints = SizeConstraints {
            min: Some(Size::new(1004.0, 800.0)),
            max: None,
        };
        assert_eq!(
            compute_placement(slot(), constraints),
            Rect::new(-2.0, 0.0, 1004.0, 800.0)
        );
    }

    #[test]
    fn single_axis_constraint_only_changes_that_axis() {
        let constraints = SizeConstraints {
            min: None,
            max: Some(Size::new(1000.0, 600.0)),
        };
        assert_eq!(
            compute_placement(slot(), constraints),
            Rect::new(0.0, 100.0, 1000.0, 600.0)
        );
    }

    #[test]
    fn unknown_constraints_return_slot_frame() {
        assert_eq!(
            compute_placement(slot(), SizeConstraints::default()),
            slot()
        );
    }
}
