use super::super::state::KnownSpaceState;
use super::KnownSpaces;
use crate::{
    FocusCommand, FocusDirection, FocusOwner, FocusWrapping, LayoutConfig, Rect, WindowClass,
    WindowId,
};
use std::collections::BTreeSet;

impl KnownSpaces {
    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        if let Some(state) = self.current_state_mut()
            && state.floating_layer.contains(window_id)
        {
            state.floating_layer.touch_recency(window_id);
        }
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        if !state.floating_layer.contains(window_id) {
            return false;
        }
        state.focus_owner = FocusOwner::Floating(window_id);
        state.floating_layer.touch_recency(window_id);
        true
    }

    pub fn toggle_floating(&mut self, _screen_bounds: Rect) -> Option<WindowClass> {
        let focused_float = self.current_state()?.focus_owner.floating_window_id();
        if let Some(window_id) = focused_float {
            let seq = self
                .first_seen
                .get(&window_id)
                .copied()
                .unwrap_or(self.next_first_seen_seq);
            self.rule_class_overrides.remove(&window_id);
            let state = self.current_state_mut()?;
            if !state.floating_layer.contains(window_id) {
                state.recover_floating_focus();
                return None;
            }
            state.floating_layer.remove(window_id);
            state.user_floating.remove(&window_id);
            state.insert_tiling_window(window_id, seq);
            state.layout_memory.forget(window_id);
            return Some(WindowClass::Tiled);
        }

        let window_id = {
            let state = self.current_state()?;
            state
                .focus_owner
                .tiling_window_id()
                .or_else(|| state.window_chain.window_ids().first().copied())?
        };
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        state.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    /// Records the class a matched rule action asked for. The classifier reads
    /// it before its own facts, so a re-read cannot pull the window back.
    pub fn set_rule_class_override(&mut self, window_id: WindowId, class: WindowClass) {
        self.rule_class_overrides.insert(window_id, class);
    }

    pub fn clear_rule_class_override(&mut self, window_id: WindowId) -> Option<WindowClass> {
        self.rule_class_overrides.remove(&window_id)
    }

    pub fn rule_class_override(&self, window_id: WindowId) -> Option<WindowClass> {
        self.rule_class_overrides.get(&window_id).copied()
    }

    /// Drop overrides for windows that no longer exist. Only call this with an
    /// inventory that was actually read (ADR-0032).
    pub fn retain_rule_class_overrides(&mut self, open: &BTreeSet<WindowId>) {
        self.rule_class_overrides
            .retain(|window_id, _| open.contains(window_id));
    }

    /// The user toggled a window a rule had marked `ignore`.
    ///
    /// The override is cleared and the window is adopted as user-floating: the
    /// first toggle of an unmanaged window starts managing it, and later
    /// toggles follow the ordinary tiling/floating cycle. Returns `None` when
    /// the window was not ignored by a rule or no Space is current.
    pub fn adopt_rule_ignored_window(&mut self, window_id: WindowId) -> Option<WindowClass> {
        if self.rule_class_overrides.get(&window_id) != Some(&WindowClass::Ignored) {
            return None;
        }
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        state.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    pub fn focus_command(
        &mut self,
        command: FocusCommand,
        floating_entry: Option<WindowId>,
    ) -> Option<bool> {
        let config = self.config.clone();
        let state = self.current_state_mut()?;
        let previous = state.focus_owner;

        if state.focus_owner.floating_window_id().is_some() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) =
                        floating_entry.or_else(|| state.floating_layer.entry_point())
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Tiling => state.focus_first_tiling_or_clear(),
                FocusCommand::ToggleLayer => state.focus_first_tiling(),
                FocusCommand::First => state.focus_first_tiling(),
                FocusCommand::Last => state.focus_last_tiling(),
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev => {}
            }
            return Some(state.focus_owner != previous);
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.focus_owner = FocusOwner::Floating(window_id);
                    state.floating_layer.touch_recency(window_id);
                }
            }
            FocusCommand::Tiling => state.focus_first_tiling_or_clear(),
            FocusCommand::ToggleLayer => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.focus_owner = FocusOwner::Floating(window_id);
                    state.floating_layer.touch_recency(window_id);
                }
            }
            FocusCommand::Left | FocusCommand::Right | FocusCommand::Up | FocusCommand::Down => {
                if let Some(window_id) =
                    directional_chain_neighbour(state, &config, command.direction()?, true)
                {
                    state.focus_owner = FocusOwner::Tiling(window_id);
                }
            }
            FocusCommand::Next => {
                if let Some(index) = state
                    .focus_owner
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) = ids.get(index + 1) {
                        state.focus_owner = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::Prev => {
                if let Some(index) = state
                    .focus_owner
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) =
                        index.checked_sub(1).and_then(|previous| ids.get(previous))
                    {
                        state.focus_owner = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::First => state.focus_first_tiling(),
            FocusCommand::Last => state.focus_last_tiling(),
        }
        Some(state.focus_owner != previous)
    }
}

pub(super) fn directional_chain_neighbour(
    state: &KnownSpaceState,
    config: &LayoutConfig,
    direction: FocusDirection,
    allow_wrapping: bool,
) -> Option<WindowId> {
    let focused = state.focus_owner.tiling_window_id()?;
    let mut layout_config = config.clone();
    if !allow_wrapping {
        layout_config.focus_wrapping = FocusWrapping::Off;
    }
    let tree = state.spine_tree(&layout_config);
    let (node_id, _) = tree.find_leaf(focused)?;
    tree.get_tree_next(tree.find_node(node_id)?, direction)
        .and_then(|node| node.all_leaves().first().map(|(_, window_id)| *window_id))
}
