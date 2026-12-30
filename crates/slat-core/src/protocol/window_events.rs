//! Pure window-lifecycle and focus-change event handlers for [`CoreMachine`].

use super::{CoreMachine, Effect, WindowFacts};
use crate::{LogicalWindowId, SpaceId, WindowClass};

impl CoreMachine {
    pub(super) fn on_window_appeared(&mut self, facts: WindowFacts) -> Vec<Effect> {
        if self.windows.get(&facts.id) == Some(&facts) {
            return Vec::new();
        }
        let id = facts.id;
        self.windows.insert(id, facts.clone());
        self.classify_appeared_window(&facts)
    }

    pub(super) fn on_window_facts_changed(&mut self, facts: WindowFacts) -> Vec<Effect> {
        if self.windows.get(&facts.id) == Some(&facts) {
            return Vec::new();
        }
        let id = facts.id;
        let new_space = facts.space;
        let old_space = self
            .windows
            .insert(id, facts.clone())
            .map(|prev| prev.space);

        let mut affected_spaces = Vec::new();
        if let Some(prev_space) = old_space
            && prev_space != new_space
            && self.detach_window_from_space(prev_space, id)
        {
            affected_spaces.push(prev_space);
        }
        if self.maximized_window(new_space) == Some(id)
            && (!facts.is_manageable() || facts.is_hidden)
        {
            if let Some(state) = self.spaces.get_mut(&new_space) {
                state.maximized = None;
            }
            if !affected_spaces.contains(&new_space) {
                affected_spaces.push(new_space);
            }
        }

        let class = self.effective_window_class(new_space, &facts);
        match class {
            WindowClass::Tiled => {
                // A standard tiled window entering a maximizing Space exits
                // Maximize so the updated chain lays out cleanly.
                let joining_new = !self
                    .spaces
                    .get(&new_space)
                    .is_some_and(|state| state.chain.contains(id));
                if let Some(state) = self.spaces.get_mut(&new_space) {
                    state.floating.remove(id);
                    if joining_new {
                        state.maximized = None;
                    }
                }
                self.add_to_chain(new_space, id);
                if !self.is_maximizing(new_space) && !affected_spaces.contains(&new_space) {
                    affected_spaces.push(new_space);
                }
            }
            WindowClass::Floating => {
                if self.remove_from_chain(new_space, id)
                    && !self.is_maximizing(new_space)
                    && !affected_spaces.contains(&new_space)
                {
                    affected_spaces.push(new_space);
                }
                let state = self.spaces.entry(new_space).or_default();
                if !state.floating.contains(id) {
                    state.floating.add(id);
                }
            }
            WindowClass::Ignored => {
                if self.remove_from_chain(new_space, id)
                    && !self.is_maximizing(new_space)
                    && !affected_spaces.contains(&new_space)
                {
                    affected_spaces.push(new_space);
                }
                if let Some(state) = self.spaces.get_mut(&new_space) {
                    state.floating.remove(id);
                }
            }
        }

        let mut effects = Vec::new();
        for space in affected_spaces {
            if !self.is_maximizing(space) {
                effects.extend(self.layout_effects_for_space(space));
            }
        }
        effects
    }

    pub(super) fn on_window_closed(&mut self, id: LogicalWindowId) -> Vec<Effect> {
        let Some(removed) = self.windows.remove(&id) else {
            return Vec::new();
        };
        self.rule_decisions.remove(id);
        self.rule_class_overrides.remove(&id);
        let needs_layout = self.detach_window_from_space(removed.space, id);
        if needs_layout && !self.is_maximizing(removed.space) {
            return self.layout_effects_for_space(removed.space);
        }
        Vec::new()
    }

    /// Remove `id` from `space`'s MRU, floating, user-floating, Maximize, and
    /// Window Chain state. Returns `true` if `space` needs a layout pass.
    fn detach_window_from_space(&mut self, space: SpaceId, id: LogicalWindowId) -> bool {
        let exited_max = self.maximized_window(space) == Some(id);
        if let Some(state) = self.spaces.get_mut(&space) {
            state.mru.retain(|existing| *existing != id);
            state.floating.remove(id);
            state.user_floating.remove(&id);
            if exited_max {
                state.maximized = None;
            }
        }
        self.remove_from_chain(space, id) || exited_max
    }

    pub(super) fn on_focus_changed(&mut self, focused: Option<LogicalWindowId>) -> Vec<Effect> {
        let Some(id) = focused else {
            return Vec::new();
        };
        let Some(space) = self.windows.get(&id).map(|facts| facts.space) else {
            return Vec::new();
        };
        if let Some(state) = self.spaces.get_mut(&space)
            && state.floating.contains(id)
        {
            state.floating.touch_recency(id);
        }
        self.touch_mru(space, id);
        self.evaluate_maximize_on_focus(id)
    }
}
