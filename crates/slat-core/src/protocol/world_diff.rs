//! Pure snapshot-diff logic for [`CoreMachine::apply_facts`].

use super::{CoreMachine, Effect, WindowFacts, WindowOrigin, WorldFacts};
use crate::{LogicalWindowId, SpaceId, WindowClass};
use std::collections::BTreeSet;
use std::collections::btree_map::Entry;

impl CoreMachine {
    pub(super) fn apply_world_facts(&mut self, facts: &WorldFacts) -> Vec<Effect> {
        let mut effects = Vec::new();
        let mut dirty_spaces: BTreeSet<SpaceId> = BTreeSet::new();

        // 1. Diff display & visible-Space topology first so layout calculations
        //    and rule Space resolution observe the latest frames/Spaces.
        self.diff_topology(&facts.displays, &mut effects, &mut dirty_spaces);

        // 2. Diff managed window set: departures first, then appearances and
        //    attribute/Space changes.
        let mut extra_effects = Vec::new();
        let snapshot_ids: BTreeSet<LogicalWindowId> =
            facts.windows.iter().map(|win| win.id).collect();
        let closed_ids: Vec<LogicalWindowId> = self
            .windows
            .keys()
            .copied()
            .filter(|id| !snapshot_ids.contains(id))
            .collect();
        for id in closed_ids {
            if let Some(space) = self.apply_window_closed(id) {
                dirty_spaces.insert(space);
            }
        }

        for win in &facts.windows {
            if let Entry::Vacant(entry) = self.windows.entry(win.id) {
                entry.insert(win.clone());
                self.classify_appeared_window(
                    win,
                    facts.focus,
                    &mut dirty_spaces,
                    &mut extra_effects,
                );
                continue;
            }
            let unchanged_from_last = self
                .last_observed_windows
                .get(&win.id)
                .is_some_and(|prev| prev.same_attributes(win));
            let unchanged_from_current = self
                .windows
                .get(&win.id)
                .is_some_and(|curr| curr.same_attributes(win));
            if unchanged_from_last || unchanged_from_current {
                continue;
            }
            self.apply_window_facts_changed(win, facts.focus, &mut dirty_spaces);
        }

        self.last_observed_windows = facts
            .windows
            .iter()
            .map(|win| (win.id, win.clone()))
            .collect();

        for space in dirty_spaces {
            if !self.is_maximizing(space) {
                effects.extend(self.layout_effects_for_space(space));
            }
        }
        effects.extend(extra_effects);

        // 3. Diff system focus after windows are settled so newly appeared
        //    windows can enter MRU and trigger Maximize auto-exit checks.
        if facts.focus != self.last_focus {
            self.last_focus = facts.focus;
            effects.extend(self.apply_focus_changed(facts.focus));
        }

        effects
    }

    fn diff_topology(
        &mut self,
        displays: &[super::DisplaySpaces],
        effects: &mut Vec<Effect>,
        dirty_spaces: &mut BTreeSet<SpaceId>,
    ) {
        if self.displays == displays {
            return;
        }
        let new_visible_spaces: Vec<SpaceId> =
            displays.iter().filter_map(|d| d.current_space).collect();
        let new_active_display = displays.iter().find(|d| d.is_active).map(|d| d.id.clone());
        let new_active_space = new_active_display
            .as_ref()
            .and_then(|active_id| {
                displays
                    .iter()
                    .find(|d| &d.id == active_id)
                    .and_then(|d| d.current_space)
            })
            .or_else(|| displays.iter().find_map(|d| d.current_space));

        if self.visible_spaces != new_visible_spaces {
            effects.extend(self.exit_maximize_on_hidden_spaces(&new_visible_spaces));
            self.visible_spaces = new_visible_spaces;
        }
        self.displays = displays.to_vec();
        self.active_display = new_active_display;
        self.active_space = new_active_space;
        if let Some(space) = self.active_space
            && !self.is_maximizing(space)
        {
            dirty_spaces.insert(space);
        }
    }

    fn apply_window_facts_changed(
        &mut self,
        facts: &WindowFacts,
        snapshot_focus: Option<LogicalWindowId>,
        dirty_spaces: &mut BTreeSet<SpaceId>,
    ) {
        let id = facts.id;
        let new_space = facts.space;
        let old_space = self
            .windows
            .insert(id, facts.clone())
            .map(|prev| prev.space);

        if let Some(prev_space) = old_space
            && prev_space != new_space
            && self.detach_window_from_space(prev_space, id)
        {
            dirty_spaces.insert(prev_space);
        }
        if self.maximized_window(new_space) == Some(id)
            && (!facts.is_manageable() || facts.is_hidden)
        {
            if let Some(state) = self.spaces.get_mut(&new_space) {
                state.maximized = None;
            }
            dirty_spaces.insert(new_space);
        }

        let class = self.effective_window_class(new_space, facts);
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
                if joining_new {
                    self.insert_by_origin(new_space, id, facts.origin, snapshot_focus);
                }
                if !self.is_maximizing(new_space) {
                    dirty_spaces.insert(new_space);
                }
            }
            WindowClass::Floating => {
                if self.remove_from_chain(new_space, id) && !self.is_maximizing(new_space) {
                    dirty_spaces.insert(new_space);
                }
                let state = self.spaces.entry(new_space).or_default();
                if !state.floating.contains(id) {
                    state.floating.add(id);
                }
            }
            WindowClass::Ignored => {
                if self.remove_from_chain(new_space, id) && !self.is_maximizing(new_space) {
                    dirty_spaces.insert(new_space);
                }
                if let Some(state) = self.spaces.get_mut(&new_space) {
                    state.floating.remove(id);
                }
            }
        }
    }

    fn apply_window_closed(&mut self, id: LogicalWindowId) -> Option<SpaceId> {
        let removed = self.windows.remove(&id)?;
        self.rule_decisions.remove(id);
        self.rule_class_overrides.remove(&id);
        let needs_layout = self.detach_window_from_space(removed.space, id);
        if needs_layout && !self.is_maximizing(removed.space) {
            Some(removed.space)
        } else {
            None
        }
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

    fn apply_focus_changed(&mut self, focused: Option<LogicalWindowId>) -> Vec<Effect> {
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

    pub(super) fn insert_by_origin(
        &mut self,
        space: SpaceId,
        id: LogicalWindowId,
        origin: WindowOrigin,
        snapshot_focus: Option<LogicalWindowId>,
    ) {
        match origin {
            WindowOrigin::Appeared => {
                let anchor = self.focus_anchor_in_space(space, snapshot_focus);
                self.insert_after_focus_in_chain(space, id, anchor);
            }
            WindowOrigin::Restored => {
                self.restore_into_chain(space, id);
            }
            WindowOrigin::Migrated | WindowOrigin::Existing => {
                self.add_to_chain(space, id);
            }
        }
    }

    fn focus_anchor_in_space(
        &self,
        space: SpaceId,
        snapshot_focus: Option<LogicalWindowId>,
    ) -> Option<LogicalWindowId> {
        let state = self.spaces.get(&space)?;
        snapshot_focus
            .filter(|id| state.chain.contains(*id))
            .or_else(|| self.last_focus.filter(|id| state.chain.contains(*id)))
            .or_else(|| {
                state
                    .mru
                    .iter()
                    .copied()
                    .find(|id| state.chain.contains(*id))
            })
    }
}
