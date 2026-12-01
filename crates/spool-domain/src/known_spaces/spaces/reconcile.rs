use super::super::types::{ActiveSpaceOutcome, LiveWindowReconcileOutcome};
use super::KnownSpaces;
use crate::{
    ContainerNode, FocusOwner, LiveWindow, NodeId, Rect, SlotProfile, SpaceId, WindowChain,
    WindowChainEntry, WindowClass, WindowFacts, WindowId, WindowLimits,
};
use std::collections::{BTreeMap, BTreeSet};

impl KnownSpaces {
    /// World-import seam retained for deterministic probes. It imports the
    /// leaf order into the Window Chain; no Container Tree is retained.
    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) -> ActiveSpaceOutcome {
        let windows = root
            .as_ref()
            .map(ContainerNode::all_leaves)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, window_id)| window_id)
            .collect::<Vec<_>>();
        let imported_profile = root
            .as_ref()
            .map(|root| profile_from_tree(root, windows.len()))
            .unwrap_or_default();
        let entries = windows
            .into_iter()
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain = WindowChain::from_entries(entries);
        state.slot_profile = imported_profile;
        state.ensure_profile_for_chain();
        state.focus_first_tiling_or_clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) -> ActiveSpaceOutcome {
        let config = self.config.clone();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        let window_id = node_id.and_then(|node_id| state.window_for_node(node_id, &config));
        state.focus_owner = window_id
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
        ActiveSpaceOutcome::Applied
    }

    pub fn set_focused_window(&mut self, window_id: Option<WindowId>) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.focus_owner = window_id
            .filter(|window_id| state.window_chain.contains(*window_id))
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
        ActiveSpaceOutcome::Applied
    }

    pub fn retile(&mut self, window_ids: &[WindowId], _screen_bounds: Rect) -> ActiveSpaceOutcome {
        let floating = self
            .current_state()
            .map(|state| {
                state
                    .floating_layer
                    .order()
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let entries = window_ids
            .iter()
            .copied()
            .filter(|window_id| !floating.contains(window_id))
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect::<Vec<_>>();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain = WindowChain::from_entries(entries);
        state.ensure_profile_for_chain();
        state.layout_memory.clear();
        state.focus_first_tiling_or_clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn insert_dwindle(
        &mut self,
        window_ids: &[WindowId],
        _screen_bounds: Rect,
    ) -> ActiveSpaceOutcome {
        let existing = self
            .current_state()
            .map(|state| {
                state
                    .window_chain
                    .window_ids()
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        let discovered = window_ids
            .iter()
            .copied()
            .filter(|window_id| !existing.contains(window_id))
            .map(|window_id| WindowChainEntry {
                window_id,
                first_seen_seq: self.assign_first_seen(window_id),
            })
            .collect::<Vec<_>>();
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.window_chain.append_discovered(discovered);
        state.ensure_profile_for_chain();
        if let Some(last) = window_ids.last().copied()
            && state.window_chain.contains(last)
        {
            state.focus_tiling_window(last);
        }
        ActiveSpaceOutcome::Applied
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.remove_tiling_window(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        ActiveSpaceOutcome::Applied
    }

    /// Reconciles a same-round batch in desktop snapshot order. New eligible
    /// windows are inserted after the then-current focus, so the last inserted
    /// window owns focus.
    pub fn reconcile_live_windows(
        &mut self,
        live_windows: &[LiveWindow],
        _screen_bounds: Rect,
    ) -> Vec<LiveWindowReconcileOutcome> {
        let Some(space) = self.current_space else {
            return Vec::new();
        };
        let existing = self
            .spaces
            .get(&space)
            .map(|state| {
                state
                    .window_chain
                    .entries()
                    .iter()
                    .map(|entry| (entry.window_id, entry.first_seen_seq))
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        let departure_slots = self
            .spaces
            .get(&space)
            .map(|state| state.departure_slots.clone())
            .unwrap_or_default();
        let mut discovered = Vec::new();
        for (snapshot_index, live) in live_windows.iter().enumerate() {
            if existing.contains_key(&live.id()) {
                continue;
            }
            let seq = if let Some(sequence) = self.first_seen.get(&live.id()).copied() {
                sequence
            } else {
                let sequence = self.next_first_seen_seq;
                self.next_first_seen_seq += 1;
                self.first_seen.insert(live.id(), sequence);
                sequence
            };
            discovered.push((seq, snapshot_index, live.id()));
        }
        discovered.sort_by_key(|(seq, snapshot_index, window_id)| {
            departure_slots
                .get(window_id)
                .map_or((1, 0, *seq, *snapshot_index), |slot| {
                    (0, *slot, *seq, *snapshot_index)
                })
        });
        let arrival_order = discovered
            .into_iter()
            .enumerate()
            .map(|(order, (_, _, window_id))| (window_id, order))
            .collect::<BTreeMap<_, _>>();
        let mut ordered = live_windows.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|live| arrival_order.get(&live.id()).copied().unwrap_or(usize::MAX));
        ordered
            .into_iter()
            .map(|live| self.reconcile_live_window_outcome(live))
            .collect()
    }

    pub fn reconcile_live_window(
        &mut self,
        live: &LiveWindow,
        _screen_bounds: Rect,
    ) -> Option<WindowClass> {
        self.reconcile_live_window_outcome(live).class
    }

    fn reconcile_live_window_outcome(&mut self, live: &LiveWindow) -> LiveWindowReconcileOutcome {
        let Some(space) = self.current_space else {
            return LiveWindowReconcileOutcome {
                window_id: live.id(),
                class: None,
                restored_slot: None,
            };
        };
        self.reconcile_live_window_in_space_outcome(space, live)
    }

    /// Classify and insert one window into `space`, whether or not that Space
    /// is the current one.
    ///
    /// The appeared-window fast path writes into the Space a live membership
    /// read names, which on a multi-display desk is often not the Space the
    /// engine currently models. Going through the same per-window decision as
    /// a reconcile pass keeps classification, first-seen ordering and departure
    /// slot restoration identical; only the traversal that surrounds it is
    /// skipped.
    pub fn reconcile_live_window_in_space(
        &mut self,
        space: SpaceId,
        live: &LiveWindow,
        _screen_bounds: Rect,
    ) -> Option<WindowClass> {
        self.reconcile_live_window_in_space_outcome(space, live)
            .class
    }

    fn reconcile_live_window_in_space_outcome(
        &mut self,
        space: SpaceId,
        live: &LiveWindow,
    ) -> LiveWindowReconcileOutcome {
        let window_id = live.id();
        let tiling_eligible = live.is_tiling_eligible();
        let already_in_chain = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.window_chain.contains(window_id));
        let sequence = (!already_in_chain).then(|| self.assign_first_seen(window_id));
        let rule_override = self.rule_class_overrides.get(&window_id).copied();
        let Some(state) = self.spaces.get_mut(&space) else {
            return LiveWindowReconcileOutcome {
                window_id,
                class: None,
                restored_slot: None,
            };
        };
        let facts = WindowFacts::from(live);
        let class = if let Some(rule_class) = rule_override {
            rule_class
        } else if state.user_floating.contains(&window_id) {
            state.floating_layer.record_class(
                window_id,
                WindowClass::Floating,
                facts,
                live.is_resizable,
            );
            WindowClass::Floating
        } else {
            let mut classified = state
                .floating_layer
                .classify(window_id, facts, live.is_resizable);
            if classified == WindowClass::Tiled && !tiling_eligible {
                classified = WindowClass::Floating;
            }
            // ADR-0032: a read that carried no Accessibility facts is a
            // missing fact, not a window saying it is no longer tiled. An
            // existing chain member stays where it is until a readable read
            // answers; the next pass corrects it either way. A window the
            // pass has not seen before still has to earn a slot from readable
            // facts, so it keeps the conservative floating default.
            if classified == WindowClass::Floating
                && already_in_chain
                && !live.has_accessibility_facts()
            {
                WindowClass::Tiled
            } else {
                classified
            }
        };
        let restored_slot = match class {
            WindowClass::Tiled => {
                state.user_floating.remove(&window_id);
                state.floating_layer.remove(window_id);
                if !state.window_chain.contains(window_id) {
                    let restored_slot =
                        state.insert_tiling_window_with_restore(window_id, sequence.unwrap_or(0));
                    state.layout_memory.forget(window_id);
                    restored_slot
                } else {
                    None
                }
            }
            WindowClass::Floating => {
                let focus_before = state.focus_owner;
                state.remove_tiling_window(window_id);
                if !state.floating_layer.contains(window_id) {
                    state.floating_layer.add(window_id);
                }
                let maximizes_this_window = state
                    .maximize
                    .as_ref()
                    .is_some_and(|maximize| maximize.target == window_id);
                if maximizes_this_window {
                    state.focus_owner = FocusOwner::Floating(window_id);
                } else if state.maximize.is_some() {
                    state.focus_owner = focus_before;
                    state.restore_focus_owner();
                } else if state.focus_owner == FocusOwner::None {
                    state.focus_owner = FocusOwner::Floating(window_id);
                }
                None
            }
            WindowClass::Ignored => {
                state.forget_window(window_id);
                None
            }
        };
        LiveWindowReconcileOutcome {
            window_id,
            class: Some(class),
            restored_slot,
        }
    }

    /// The one write a settled layout pass would owe `window_id` in `space`.
    ///
    /// `limits` and `live_frame` come from a direct read of that window, so
    /// this answers while the whole-session snapshot generation is still
    /// invalidated. The target is the same `compute_layout` /
    /// `evaluate_window_state_with_frame` decision a reconcile makes; the
    /// "already in place" test is the same tolerance rule, which is what makes
    /// the following settled pass skip the write instead of repeating it.
    pub fn planned_window_write(
        &self,
        space: SpaceId,
        window_id: WindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
        screen_bounds: Rect,
    ) -> Option<crate::PlannedWindowWrite> {
        let tree = self.spaces.get(&space)?.spine_tree(&self.config);
        let (node_id, _) = tree.find_leaf(window_id)?;
        let container_rect = *tree.compute_layout(screen_bounds).get(&node_id)?;
        crate::planned_window_write(
            limits,
            live_frame,
            container_rect,
            screen_bounds,
            &self.config,
        )
    }
}

fn profile_from_tree(root: &ContainerNode, window_count: usize) -> SlotProfile {
    let mut ratios = Vec::new();
    let mut node = root;
    for _ in 0..window_count.saturating_sub(1) {
        let ContainerNode::Split {
            children,
            ratios: weights,
            ..
        } = node
        else {
            break;
        };
        if children.len() < 2 || weights.len() < 2 {
            break;
        }
        let sum = weights.iter().sum::<f64>();
        if sum > 0.0 {
            ratios.push((weights[0] / sum).clamp(0.000_001, 0.999_999));
        }
        node = &children[1];
    }
    SlotProfile::from_ratios(ratios).unwrap_or_default()
}
