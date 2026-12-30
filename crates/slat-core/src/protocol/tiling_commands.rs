//! Pure single-space tiling command handlers (`Swap`, `SwapSlots`, ratio
//! adjustments, and profile reset/undo) for [`CoreMachine`].

use super::layout::{
    directional_chain_neighbour, focused_ratio_slot, focused_share, next_focused_share,
};
use super::{ChainEdge, CommandOutcome, CommandRejection, CoreMachine, Effect, LayoutRatioAction};
use crate::{FocusDirection, LogicalWindowId, SlotProfile, WindowChain};

impl CoreMachine {
    pub(super) fn cmd_swap(
        &mut self,
        direction: FocusDirection,
        focused: Option<LogicalWindowId>,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(source) = focused else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        };
        if !state.chain.contains(source) {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        }
        let Some(target) = directional_chain_neighbour(&state.chain, source, direction) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoNeighbour),
                Vec::new(),
            );
        };
        let mut entries = state.chain.entries().to_vec();
        let (Some(a), Some(b)) = (
            entries.iter().position(|entry| entry.window_id == source),
            entries.iter().position(|entry| entry.window_id == target),
        ) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        entries.swap(a, b);
        state.chain = WindowChain::from_entries(entries);
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_swap_slots(
        &mut self,
        slot_a: usize,
        slot_b: usize,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        if slot_a >= state.chain.len() || slot_b >= state.chain.len() {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        }
        if slot_a == slot_b {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }
        let mut entries = state.chain.entries().to_vec();
        entries.swap(slot_a, slot_b);
        state.chain = WindowChain::from_entries(entries);
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_insert_focused(
        &mut self,
        edge: ChainEdge,
        focused: Option<LogicalWindowId>,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(window_id) = focused else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        };
        if !state.chain.contains(window_id) {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        }
        let target_slot = match edge {
            ChainEdge::First => 0,
            ChainEdge::Last => state.chain.len().saturating_sub(1),
        };
        self.cmd_insert_window(window_id, target_slot)
    }

    pub(super) fn cmd_insert_window(
        &mut self,
        window_id: LogicalWindowId,
        slot: usize,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        if slot >= state.chain.len() {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        }
        let mut entries = state.chain.entries().to_vec();
        let Some(current_slot) = entries
            .iter()
            .position(|entry| entry.window_id == window_id)
        else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        if current_slot == slot {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }
        let entry = entries.remove(current_slot);
        entries.insert(slot, entry);
        state.chain = WindowChain::from_entries(entries);
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_adjust_layout_ratio(
        &mut self,
        action: LayoutRatioAction,
        focused: Option<LogicalWindowId>,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(window_id) = focused else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        };
        if !state.chain.contains(window_id) {
            return (
                CommandOutcome::Rejected(CommandRejection::RequiresTiledWindow),
                Vec::new(),
            );
        }
        let Some((slot, focus_is_second)) = focused_ratio_slot(&state.chain, window_id) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoNeighbour),
                Vec::new(),
            );
        };
        let share = focused_share(state.profile.ratio(slot), focus_is_second);
        let target_share = next_focused_share(share, action, &self.layout_params);
        let target_ratio = if focus_is_second {
            1.0 - target_share
        } else {
            target_share
        };
        let changed = state.profile.set_ratio(slot, target_ratio);
        state.reset_snapshot = None;
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed }, effects)
    }

    pub(super) fn cmd_set_slot_profile_ratio(
        &mut self,
        slot: usize,
        ratio: f64,
    ) -> (CommandOutcome, Vec<Effect>) {
        if !SlotProfile::is_valid_ratio(ratio) {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        }
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        let editable_slots = state
            .chain
            .len()
            .saturating_sub(1)
            .max(state.profile.ratios().len());
        if slot >= editable_slots {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        }
        let changed = state.profile.set_ratio(slot, ratio);
        state.reset_snapshot = None;
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed }, effects)
    }

    pub(super) fn cmd_reset_slot_profile(&mut self) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let snapshot = state.profile.clone();
        let slots = state.chain.len().saturating_sub(1);
        let mut reset = SlotProfile::default();
        reset.ensure_len(slots.max(snapshot.ratios().len()));
        if state.profile == reset {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }
        state.profile = reset;
        state.reset_snapshot = Some(snapshot);
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_undo_slot_profile_reset(&mut self) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(state) = self.spaces.get_mut(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let Some(snapshot) = state.reset_snapshot.take() else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };
        state.profile = snapshot;
        let effects = self.layout_effects_for_space(space);
        (CommandOutcome::Applied { changed: true }, effects)
    }
}
