use super::super::types::{
    ActiveSpaceOutcome, LiveWindowReconcileOutcome, ReconcileWindow, ReconcileWindowFacts,
};
use super::KnownSpaces;
use crate::{
    ContainerNode, FocusOwner, LayoutRecord, LogicalWindowId, Rect, SlotProfile, SpaceId,
    WindowChain, WindowChainEntry, WindowClass, WindowClassificationFacts,
};
use std::collections::{BTreeMap, BTreeSet};

impl<E: LayoutRecord, F> KnownSpaces<E, F> {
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
        ActiveSpaceOutcome::Applied
    }

    pub fn retile(
        &mut self,
        window_ids: &[LogicalWindowId],
        _screen_bounds: Rect,
    ) -> ActiveSpaceOutcome {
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
        ActiveSpaceOutcome::Applied
    }

    pub fn insert_dwindle(
        &mut self,
        window_ids: &[LogicalWindowId],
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
        ActiveSpaceOutcome::Applied
    }

    pub fn add_floating_window(&mut self, window_id: LogicalWindowId) -> ActiveSpaceOutcome {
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
    pub fn reconcile_live_windows<W: ReconcileWindow>(
        &mut self,
        live_windows: &[W],
        _screen_bounds: Rect,
        focus: FocusOwner,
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
        let candidates = live_windows
            .iter()
            .map(ReconcileWindow::reconcile_facts)
            .collect::<Vec<_>>();
        let mut discovered = Vec::new();
        for (snapshot_index, candidate) in candidates.iter().enumerate() {
            let window_id = candidate.window_id;
            if existing.contains_key(&window_id) {
                continue;
            }
            let seq = if let Some(sequence) = self.first_seen.get(&window_id).copied() {
                sequence
            } else {
                let sequence = self.next_first_seen_seq;
                self.next_first_seen_seq += 1;
                self.first_seen.insert(window_id, sequence);
                sequence
            };
            discovered.push((seq, snapshot_index, window_id));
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
        let mut ordered = (0..candidates.len()).collect::<Vec<_>>();
        ordered.sort_by_key(|index| {
            arrival_order
                .get(&candidates[*index].window_id)
                .copied()
                .unwrap_or(usize::MAX)
        });
        // Same-round discoveries keep first-seen order: each newly inserted
        // window becomes the anchor for the next one, exactly as the old
        // derived Focus Owner did when it moved to the last insertion. The
        // focus the caller passed anchors the batch; it is not the engine's
        // focus and is never written back.
        let mut anchor = focus;
        ordered
            .into_iter()
            .map(|index| {
                let candidate = &candidates[index];
                let outcome = self.reconcile_live_window_outcome(candidate, anchor);
                let inserted = outcome.class == Some(WindowClass::Tiled)
                    && self
                        .current_state()
                        .is_some_and(|state| state.window_chain.contains(candidate.window_id));
                if inserted {
                    anchor = FocusOwner::Tiling(candidate.window_id);
                }
                outcome
            })
            .collect()
    }

    fn reconcile_live_window_outcome(
        &mut self,
        candidate: &ReconcileWindowFacts,
        focus: FocusOwner,
    ) -> LiveWindowReconcileOutcome {
        let Some(space) = self.current_space else {
            return LiveWindowReconcileOutcome {
                window_id: candidate.window_id,
                class: None,
                restored_slot: None,
            };
        };
        self.reconcile_live_window_in_space_outcome(space, candidate, focus)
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
    pub fn reconcile_live_window_in_space<W: ReconcileWindow>(
        &mut self,
        space: SpaceId,
        live: &W,
        _screen_bounds: Rect,
        focus: FocusOwner,
    ) -> Option<WindowClass> {
        let candidate = live.reconcile_facts();
        self.reconcile_live_window_in_space_outcome(space, &candidate, focus)
            .class
    }

    fn reconcile_live_window_in_space_outcome(
        &mut self,
        space: SpaceId,
        candidate: &ReconcileWindowFacts,
        focus: FocusOwner,
    ) -> LiveWindowReconcileOutcome {
        let window_id = candidate.window_id;
        let tiling_eligible = candidate.is_tiling_eligible;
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
        let facts = WindowClassificationFacts {
            layer: candidate.classification.layer,
            is_on_screen: candidate.classification.is_on_screen,
            subrole: candidate.classification.subrole.clone(),
        };
        let class = if let Some(rule_class) = rule_override {
            rule_class
        } else if state.user_floating.contains(&window_id) {
            state.floating_classes.record_class(
                window_id,
                WindowClass::Floating,
                facts,
                candidate.is_resizable,
            );
            WindowClass::Floating
        } else {
            let mut classified =
                state
                    .floating_classes
                    .classify(window_id, facts, candidate.is_resizable);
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
                && !candidate.has_accessibility_facts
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
                    let restored_slot = state.insert_tiling_window_with_restore(
                        window_id,
                        sequence.unwrap_or(0),
                        focus,
                    );
                    state.layout_memory.forget(window_id);
                    restored_slot
                } else {
                    None
                }
            }
            WindowClass::Floating => {
                state.remove_tiling_window(window_id);
                if !state.floating_layer.contains(window_id) {
                    state.floating_layer.add(window_id);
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
