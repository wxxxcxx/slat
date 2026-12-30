//! Pure Spine Tree slot-rectangle computation, directional neighbour lookup,
//! and focused-share ratio math for `CoreMachine`.

use crate::{
    DEFAULT_RATIO_PRESETS, DEFAULT_RATIO_STEP, FocusDirection, FocusWrapping, LayoutPadding,
    LogicalWindowId, RATIO_SHARE_MAX, RATIO_SHARE_MIN, Rect, SlotProfile, WindowChain,
};

/// Default per-container inner padding (points on every side).
pub const DEFAULT_CONTAINER_PADDING: f64 = 6.0;

const RATIO_PRESET_EPSILON: f64 = 1e-9;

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
