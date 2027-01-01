use super::super::types::{ContainerSwapOutcome, ContainerSwapRejection, WindowInsertError};
use super::KnownSpaces;
use super::focus_and_rules::directional_chain_neighbour;
use crate::{
    ChainEdge, ContainerId, FocusDirection, FocusOwner, LayoutRecord, LogicalWindowId, NodeId,
    WindowChain, spine_leaf_id,
};
use std::collections::BTreeSet;

impl<E: LayoutRecord, F> KnownSpaces<E, F> {
    pub fn swap_windows(&mut self, first: LogicalWindowId, second: LogicalWindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        let mut entries = state.window_chain.entries().to_vec();
        let Some(first_index) = entries.iter().position(|entry| entry.window_id == first) else {
            return false;
        };
        let Some(second_index) = entries.iter().position(|entry| entry.window_id == second) else {
            return false;
        };
        entries.swap(first_index, second_index);
        state.window_chain = WindowChain::from_entries(entries);
        true
    }

    /// Moves an existing Window Chain entry to an exact slot. Slots are
    /// interpreted against the pre-move chain, so `len - 1` and `len` both
    /// address the final position. Window membership and Slot Profile are
    /// unchanged; an unknown window or out-of-range slot is rejected atomically.
    pub fn insert_window(
        &mut self,
        window_id: LogicalWindowId,
        slot: usize,
    ) -> Result<usize, WindowInsertError> {
        let Some(state) = self.current_state_mut() else {
            return Err(WindowInsertError::NoActiveSpace);
        };
        if slot > state.window_chain.len() {
            return Err(WindowInsertError::InvalidSlot);
        }
        let mut entries = state.window_chain.entries().to_vec();
        let Some(existing) = entries
            .iter()
            .position(|entry| entry.window_id == window_id)
        else {
            return Err(WindowInsertError::UnknownWindow);
        };
        let entry = entries.remove(existing);
        let inserted = slot.min(entries.len());
        entries.insert(inserted, entry);
        state.window_chain = WindowChain::from_entries(entries);
        Ok(inserted)
    }

    pub fn insert_focused_at_edge(
        &mut self,
        edge: ChainEdge,
        focus: FocusOwner,
    ) -> Result<usize, WindowInsertError> {
        let Some(state) = self.current_state() else {
            return Err(WindowInsertError::NoActiveSpace);
        };
        let window_id = focus
            .tiling_window_id()
            .ok_or(WindowInsertError::NoFocusedWindow)?;
        let slot = match edge {
            ChainEdge::First => 0,
            ChainEdge::Last => state.window_chain.len(),
        };
        self.insert_window(window_id, slot)
    }

    pub fn swap_focused(
        &mut self,
        direction: FocusDirection,
        focus: FocusOwner,
    ) -> ContainerSwapOutcome {
        self.swap_focused_window(direction, focus)
    }

    pub fn swap_focused_window(
        &mut self,
        direction: FocusDirection,
        focus: FocusOwner,
    ) -> ContainerSwapOutcome {
        let Some(state) = self.current_state() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer);
        };
        let Some(source_window) = focus.tiling_window_id() else {
            // A Floating Focus Owner has no tiled container to swap.
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::UnsupportedContainer);
        };
        let Some(target_window) =
            directional_chain_neighbour(state, &self.config, direction, false, focus)
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour);
        };
        let source_id = state
            .window_chain
            .position(source_window)
            .map(spine_leaf_id)
            .unwrap_or(NodeId(0));
        let target_id = state
            .window_chain
            .position(target_window)
            .map(spine_leaf_id)
            .unwrap_or(NodeId(0));
        if self.swap_windows(source_window, target_window) {
            ContainerSwapOutcome::Swapped {
                container_a: source_id,
                container_b: target_id,
            }
        } else {
            ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound)
        }
    }

    pub fn swap_containers(
        &mut self,
        container_a: ContainerId,
        container_b: ContainerId,
    ) -> ContainerSwapOutcome {
        let (ContainerId::Tiling(node_a), ContainerId::Tiling(node_b)) = (container_a, container_b)
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::UnsupportedContainer);
        };
        if node_a == node_b {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::SameContainer);
        }
        let Some(state) = self.current_state() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer);
        };
        let Some(windows_a) = state.container_window_ids(container_a, &self.config) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(windows_b) = state.container_window_ids(container_b, &self.config) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let set_a = windows_a.iter().copied().collect::<BTreeSet<_>>();
        if windows_b.iter().any(|window_id| set_a.contains(window_id)) {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::OverlappingSubtrees);
        }
        let Some(state) = self.current_state_mut() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let chain_windows = state.window_chain.window_ids();
        let Some(first_start) = chain_windows
            .iter()
            .position(|window_id| *window_id == windows_a[0])
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(second_start) = chain_windows
            .iter()
            .position(|window_id| *window_id == windows_b[0])
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let entries = state.window_chain.entries().to_vec();
        let (first_start, first_windows, second_start, second_windows) =
            if first_start < second_start {
                (first_start, windows_a, second_start, windows_b)
            } else {
                (second_start, windows_b, first_start, windows_a)
            };
        let first_len = first_windows.len();
        let second_len = second_windows.len();
        let mut swapped = Vec::with_capacity(entries.len());
        swapped.extend_from_slice(&entries[..first_start]);
        swapped.extend(
            entries[second_start..second_start + second_len]
                .iter()
                .copied(),
        );
        swapped.extend_from_slice(&entries[first_start + first_len..second_start]);
        swapped.extend(
            entries[first_start..first_start + first_len]
                .iter()
                .copied(),
        );
        swapped.extend_from_slice(&entries[second_start + second_len..]);
        state.window_chain = WindowChain::from_entries(swapped);
        ContainerSwapOutcome::Swapped {
            container_a: node_a,
            container_b: node_b,
        }
    }
}
