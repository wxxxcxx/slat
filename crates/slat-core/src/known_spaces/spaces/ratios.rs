use super::super::types::SlotProfileEditOutcome;
use super::KnownSpaces;
use crate::{
    FocusOwner, LayoutRatioAction, LayoutRecord, LogicalWindowId, NodeId, RATIO_SHARE_MAX,
    RATIO_SHARE_MIN, Rect, Size, SlotProfile, SplitOrientation, WindowChain,
    spine_slot_for_split_id, spine_split_orientation,
};

impl<E: LayoutRecord, F> KnownSpaces<E, F> {
    pub fn set_current_slot_ratio(&mut self, slot: usize, ratio: f64) -> SlotProfileEditOutcome {
        if !SlotProfile::is_valid_ratio(ratio) {
            return SlotProfileEditOutcome::InvalidRatio;
        }
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let editable_slots = state
            .window_chain
            .len()
            .saturating_sub(1)
            .max(state.slot_profile.ratios().len());
        if slot >= editable_slots {
            return SlotProfileEditOutcome::InvalidSlot;
        }
        state.slot_profile.set_ratio(slot, ratio);
        self.reset_snapshots.remove(&space);
        SlotProfileEditOutcome::Applied
    }

    /// Applies one focused-window ratio shortcut.
    ///
    /// The target split is the innermost split that has the focused window as a
    /// direct child. In the Spine Tree projection that is slot
    /// `min(chain_index, len - 2)`: every window except the last is the first
    /// child of its own slot, and the last window is the second child of the
    /// previous slot. The stored slot ratio always belongs to the first child,
    /// so a second-child focus reads and writes the complement.
    pub fn adjust_focused_layout_ratio(
        &mut self,
        action: LayoutRatioAction,
        focus: FocusOwner,
    ) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(window_id) = focus.tiling_window_id() else {
            return SlotProfileEditOutcome::NoFocusedTilingWindow;
        };
        let Some((slot, focus_is_second)) = focused_ratio_slot(&state.window_chain, window_id)
        else {
            return SlotProfileEditOutcome::NoRatioNeighbour;
        };
        let ratio = state.slot_profile.ratio(slot);
        let share = focused_share(ratio, focus_is_second);
        let target_share = match action {
            LayoutRatioAction::Cycle => {
                next_ratio_preset(share, self.config.ratio_presets.as_slice())
            }
            LayoutRatioAction::Grow => {
                (share + self.config.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
            }
            LayoutRatioAction::Shrink => {
                (share - self.config.ratio_step).clamp(RATIO_SHARE_MIN, RATIO_SHARE_MAX)
            }
        };
        let target_ratio = if focus_is_second {
            1.0 - target_share
        } else {
            target_share
        };
        state.slot_profile.set_ratio(slot, target_ratio);
        self.reset_snapshots.remove(&space);
        SlotProfileEditOutcome::Applied
    }

    /// The focused tiled window's current share of its innermost split.
    ///
    /// The ratio shortcut writes the Slot Profile and reports only that the
    /// edit applied; the Toast scene needs the value itself, read back through
    /// the same slot/complement rule the shortcut just wrote with. `None` for
    /// no tiled focus and for a chain with no neighbour, exactly the cases the
    /// shortcut refuses.
    pub fn focused_layout_share(&self, focus: FocusOwner) -> Option<f64> {
        let state = self.spaces.get(&self.current_space?)?;
        let window_id = focus.tiling_window_id()?;
        let (slot, focus_is_second) = focused_ratio_slot(&state.window_chain, window_id)?;
        Some(focused_share(
            state.slot_profile.ratio(slot),
            focus_is_second,
        ))
    }

    pub fn reset_current_slot_profile(&mut self) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let snapshot = state.slot_profile.clone();
        let slots = state.window_chain.len().saturating_sub(1);
        let mut reset = SlotProfile::default();
        reset.ensure_len(slots.max(snapshot.ratios().len()));
        state.slot_profile = reset;
        self.reset_snapshots.insert(space, snapshot);
        SlotProfileEditOutcome::Applied
    }

    pub fn undo_current_slot_profile_reset(&mut self) -> SlotProfileEditOutcome {
        let Some(space) = self.current_space else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return SlotProfileEditOutcome::NoActiveSpace;
        };
        let Some(snapshot) = self.reset_snapshots.remove(&space) else {
            return SlotProfileEditOutcome::NoResetSnapshot;
        };
        state.slot_profile = snapshot;
        SlotProfileEditOutcome::Applied
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        _child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) -> bool {
        let Some(space) = self.current_space else {
            return false;
        };
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        let Some(slot) = spine_slot_for_split_id(split_id) else {
            return false;
        };
        if slot >= state.window_chain.len().saturating_sub(1) {
            return false;
        }
        // The spine split for `slot` alternates orientation with depth, and
        // the drag supplies that split's rect, so `min_container_size` maps
        // to the ratio range the split may occupy on each side of the handle.
        let minimum = match spine_split_orientation(slot) {
            SplitOrientation::Horizontal if parent_rect.size.width > 0.0 => {
                min_size.width / parent_rect.size.width
            }
            SplitOrientation::Vertical if parent_rect.size.height > 0.0 => {
                min_size.height / parent_rect.size.height
            }
            _ => 0.0,
        };
        let changed = state.slot_profile.adjust_ratio(slot, delta, minimum);
        if changed {
            self.reset_snapshots.remove(&space);
        }
        changed
    }
}

/// Returns the Slot Profile slot whose split separates the focused window from
/// its direct neighbour, and whether the focused window is that split's second
/// child. `None` means the chain has no adjacent split.
fn focused_ratio_slot(chain: &WindowChain, window_id: LogicalWindowId) -> Option<(usize, bool)> {
    let index = chain.position(window_id)?;
    let last = chain.len().checked_sub(1)?;
    if index == last {
        last.checked_sub(1).map(|slot| (slot, true))
    } else {
        Some((index, false))
    }
}

/// A slot ratio always belongs to the first child; a second-child focus owns
/// the complement.
fn focused_share(ratio: f64, focus_is_second: bool) -> f64 {
    if focus_is_second { 1.0 - ratio } else { ratio }
}

const RATIO_PRESET_EPSILON: f64 = 1e-9;

/// The next preset strictly above the current share, wrapping to the first.
fn next_ratio_preset(share: f64, presets: &[f64]) -> f64 {
    presets
        .iter()
        .copied()
        .find(|preset| *preset > share + RATIO_PRESET_EPSILON)
        .or_else(|| presets.first().copied())
        .unwrap_or(share)
}
