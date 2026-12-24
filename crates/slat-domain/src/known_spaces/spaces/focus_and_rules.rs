use super::super::state::KnownSpaceState;
use super::KnownSpaces;
use crate::{
    FocusCommand, FocusDirection, FocusOwner, FocusWrapping, LayoutConfig, LogicalWindowId, Rect,
    WindowClass,
};
use std::collections::BTreeSet;

/// The Focus Owner a focus command resolves to, and whether it moved.
///
/// Commands compute this and then activate the window themselves: the engine
/// never records focus, so the next command re-reads the system and continuous
/// consumers read the `FocusChanged` trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusOutcome {
    pub owner: FocusOwner,
    pub changed: bool,
}

impl KnownSpaces {
    /// Marks a floating window as the most recently used one. Recency is a
    /// durable Floating Layer fact; focus itself is not.
    pub fn focus_floating_window(&mut self, window_id: LogicalWindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        if !state.floating_layer.contains(window_id) {
            return false;
        }
        state.floating_layer.touch_recency(window_id);
        true
    }

    /// Moves the focused layer across the tiling/floating boundary.
    ///
    /// `focus` is the Focus Owner the caller resolved before the command; the
    /// returned class is the one the toggled window now has. The caller
    /// activates that window and passes its id on explicitly, so no system
    /// read is needed afterwards.
    pub fn toggle_floating(
        &mut self,
        _screen_bounds: Rect,
        focus: FocusOwner,
    ) -> Option<WindowClass> {
        let focused_float = focus.floating_window_id();
        if let Some(window_id) = focused_float {
            let seq = self
                .first_seen
                .get(&window_id)
                .copied()
                .unwrap_or(self.next_first_seen_seq);
            self.rule_class_overrides.remove(&window_id);
            let state = self.current_state_mut()?;
            if !state.floating_layer.contains(window_id) {
                return None;
            }
            state.floating_layer.remove(window_id);
            state.user_floating.remove(&window_id);
            state.insert_tiling_window(window_id, seq, focus);
            state.layout_memory.forget(window_id);
            return Some(WindowClass::Tiled);
        }

        let window_id = {
            let state = self.current_state()?;
            focus
                .tiling_window_id()
                .or_else(|| state.window_chain.window_ids().first().copied())?
        };
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        Some(WindowClass::Floating)
    }

    /// Records the class a matched rule action asked for. The classifier reads
    /// it before its own facts, so a re-read cannot pull the window back.
    pub fn set_rule_class_override(&mut self, window_id: LogicalWindowId, class: WindowClass) {
        self.rule_class_overrides.insert(window_id, class);
    }

    pub fn clear_rule_class_override(&mut self, window_id: LogicalWindowId) -> Option<WindowClass> {
        self.rule_class_overrides.remove(&window_id)
    }

    pub fn rule_class_override(&self, window_id: LogicalWindowId) -> Option<WindowClass> {
        self.rule_class_overrides.get(&window_id).copied()
    }

    /// Drop overrides for windows that no longer exist. Only call this with an
    /// inventory that was actually read (ADR-0032).
    pub fn retain_rule_class_overrides(&mut self, open: &BTreeSet<LogicalWindowId>) {
        self.rule_class_overrides
            .retain(|window_id, _| open.contains(window_id));
    }

    /// The user toggled a window a rule had marked `ignore`.
    ///
    /// The override is cleared and the window is adopted as user-floating: the
    /// first toggle of an unmanaged window starts managing it, and later
    /// toggles follow the ordinary tiling/floating cycle. Returns `None` when
    /// the window was not ignored by a rule or no Space is current.
    pub fn adopt_rule_ignored_window(&mut self, window_id: LogicalWindowId) -> Option<WindowClass> {
        if self.rule_class_overrides.get(&window_id) != Some(&WindowClass::Ignored) {
            return None;
        }
        self.rule_class_overrides.remove(&window_id);
        let state = self.current_state_mut()?;
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        Some(WindowClass::Floating)
    }

    /// Resolves one focus command against `focus`, the Focus Owner the caller
    /// read from the system before the command started.
    pub fn focus_command(
        &mut self,
        command: FocusCommand,
        floating_entry: Option<LogicalWindowId>,
        focus: FocusOwner,
    ) -> Option<FocusOutcome> {
        let config = self.config.clone();
        let state = self.current_state_mut()?;
        let mut next = focus;

        if focus == FocusOwner::None {
            next = match command {
                FocusCommand::Floating => first_floating_or_none(state, floating_entry),
                FocusCommand::Tiling => first_tiling_or_none(state),
                FocusCommand::Last => {
                    let last = last_tiling(state, FocusOwner::None);
                    if last != FocusOwner::None {
                        last
                    } else {
                        first_floating_or_none(state, floating_entry)
                    }
                }
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev
                | FocusCommand::First
                | FocusCommand::ToggleLayer => first_window_or_none(state, floating_entry),
            };
            return Some(FocusOutcome {
                owner: next,
                changed: next != focus,
            });
        }

        if focus.floating_window_id().is_some() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) =
                        floating_entry.or_else(|| state.floating_layer.entry_point())
                    {
                        state.floating_layer.touch_recency(window_id);
                        next = FocusOwner::Floating(window_id);
                    }
                }
                FocusCommand::Tiling => next = first_tiling_or_none(state),
                FocusCommand::ToggleLayer | FocusCommand::First => {
                    next = first_tiling(state, next);
                }
                FocusCommand::Last => next = last_tiling(state, next),
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev => {}
            }
            return Some(FocusOutcome {
                owner: next,
                changed: next != focus,
            });
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.floating_layer.touch_recency(window_id);
                    next = FocusOwner::Floating(window_id);
                }
            }
            FocusCommand::Tiling => next = first_tiling_or_none(state),
            FocusCommand::ToggleLayer => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.floating_layer.touch_recency(window_id);
                    next = FocusOwner::Floating(window_id);
                }
            }
            FocusCommand::Left | FocusCommand::Right | FocusCommand::Up | FocusCommand::Down => {
                if let Some(direction) = command.direction()
                    && let Some(window_id) =
                        directional_chain_neighbour(state, &config, direction, true, focus)
                {
                    next = FocusOwner::Tiling(window_id);
                }
            }
            FocusCommand::Next => {
                if let Some(index) = focus
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) = ids.get(index + 1) {
                        next = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::Prev => {
                if let Some(index) = focus
                    .tiling_window_id()
                    .and_then(|window_id| state.window_chain.position(window_id))
                {
                    let ids = state.window_chain.window_ids();
                    if let Some(window_id) =
                        index.checked_sub(1).and_then(|previous| ids.get(previous))
                    {
                        next = FocusOwner::Tiling(*window_id);
                    }
                }
            }
            FocusCommand::First => next = first_tiling(state, next),
            FocusCommand::Last => next = last_tiling(state, next),
        }
        Some(FocusOutcome {
            owner: next,
            changed: next != focus,
        })
    }
}

/// The first chain window, or no Focus Owner at all.
fn first_tiling_or_none(state: &KnownSpaceState) -> FocusOwner {
    state
        .window_chain
        .window_ids()
        .first()
        .copied()
        .map(FocusOwner::Tiling)
        .unwrap_or(FocusOwner::None)
}

fn first_floating_or_none(
    state: &mut KnownSpaceState,
    floating_entry: Option<LogicalWindowId>,
) -> FocusOwner {
    if let Some(window_id) = floating_entry.or_else(|| state.floating_layer.entry_point()) {
        state.floating_layer.touch_recency(window_id);
        FocusOwner::Floating(window_id)
    } else {
        FocusOwner::None
    }
}

/// The first tiled window on the Space, or the first floating window when no
/// tiled windows exist.
fn first_window_or_none(
    state: &mut KnownSpaceState,
    floating_entry: Option<LogicalWindowId>,
) -> FocusOwner {
    let tiling = first_tiling_or_none(state);
    if tiling != FocusOwner::None {
        tiling
    } else {
        first_floating_or_none(state, floating_entry)
    }
}

/// The first chain window, keeping `current` when the chain is empty.
fn first_tiling(state: &KnownSpaceState, current: FocusOwner) -> FocusOwner {
    state
        .window_chain
        .window_ids()
        .first()
        .copied()
        .map(FocusOwner::Tiling)
        .unwrap_or(current)
}

/// The last chain window, keeping `current` when the chain is empty.
fn last_tiling(state: &KnownSpaceState, current: FocusOwner) -> FocusOwner {
    state
        .window_chain
        .window_ids()
        .last()
        .copied()
        .map(FocusOwner::Tiling)
        .unwrap_or(current)
}

pub(super) fn directional_chain_neighbour(
    state: &KnownSpaceState,
    config: &LayoutConfig,
    direction: FocusDirection,
    allow_wrapping: bool,
    focus: FocusOwner,
) -> Option<LogicalWindowId> {
    let focused = focus.tiling_window_id()?;
    let mut layout_config = config.clone();
    if !allow_wrapping {
        layout_config.focus_wrapping = FocusWrapping::Off;
    }
    let tree = state.spine_tree_with_focus(&layout_config, focus);
    let (node_id, _) = tree.find_leaf(focused)?;
    tree.get_tree_next(tree.find_node(node_id)?, direction)
        .and_then(|node| node.all_leaves().first().map(|(_, window_id)| *window_id))
}
