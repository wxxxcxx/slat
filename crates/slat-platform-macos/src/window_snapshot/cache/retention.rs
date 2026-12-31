use super::state::{RetainedWindowFacts, SnapshotCacheState};
use crate::window_snapshot::types::{
    InvalidationScope, RecentFocusedWindow, RecentWindowFact, RefreshRequest, WindowSnapshot,
};
use slat_platform_api::legacy::{ProcessId, RecentWindowSnapshot, Window, WindowFactAge, WindowId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

impl SnapshotCacheState {
    /// Publish one generation and advance the retained-fact ledger.
    ///
    /// Returns `false` when an inventory-scoped change arrived after this pass
    /// was scheduled; that case leaves the ledger, ages and projection
    /// untouched (ADR-0034). A change scoped to one application or window does
    /// not refuse the pass: it retires only the facts read before it. A failed
    /// generation (`capture_error`) is still published so `current()` can
    /// report the error, but its empty inventory never prunes the ledger: an
    /// unreadable inventory is not proof that every window is gone.
    pub(in crate::window_snapshot) fn publish(
        &mut self,
        request: RefreshRequest,
        mut snapshot: WindowSnapshot,
    ) -> bool {
        // Only an inventory-scoped change makes a finished pass unusable: its
        // window list may no longer describe the system. A change scoped to one
        // application or window is retired per fact instead of discarding the
        // work the pass already did.
        if request.inventory_invalidation_epoch < self.latest_inventory_invalidation {
            return false;
        }
        snapshot.request_id = request.id;
        snapshot.invalidation_epoch = request.invalidation_epoch;
        if snapshot.capture_error.is_none() {
            self.retire_superseded_facts(&mut snapshot, request.invalidation_epoch);
            self.refresh_retained_facts(request.id, &mut snapshot);
        }
        if let Ok(Some(focused)) = &snapshot.focused {
            let window = snapshot
                .windows_by_id
                .get(&focused.window_id)
                .cloned()
                .unwrap_or(Window {
                    id: focused.window_id,
                    pid: focused.pid,
                    app_name: None,
                    layer: slat_platform_api::legacy::WindowLayer::Normal,
                    is_on_screen: true,
                    snapshot: None,
                    cg_bounds: None,
                });
            self.recent_focused = Some(RecentFocusedWindow {
                window,
                facts: focused.facts.clone(),
                hidden: snapshot
                    .hidden_by_pid
                    .get(&focused.pid)
                    .copied()
                    .unwrap_or(false),
            });
        } else if matches!(snapshot.focused, Ok(None)) {
            self.recent_focused = None;
        }
        self.snapshot = Some(Arc::new(snapshot));
        self.completed_request = request.id;
        self.completed_invalidation = request.invalidation_epoch;
        self.completed_inventory_invalidation = request.inventory_invalidation_epoch;
        self.in_flight = None;
        self.invalidation_log.clear();
        if request.invalidation_epoch < self.latest_invalidation {
            // A change arrived while this pass ran, so at least one fact was
            // retired above. Nothing else would read it again on a quiet
            // desktop: the daemon's next `prepare` would, but a command reader
            // (`slat status`, `live_window`) never schedules a refresh. Keep
            // one generation in flight until a pass covers every change.
            self.schedule_refresh();
        }
        true
    }

    /// Retire every fact that a change arriving during the pass has superseded.
    ///
    /// The fact is removed from `facts_by_window`, so `refresh_retained_facts`
    /// keeps the window on the retained ledger and marks it `Retained`: the
    /// older value stays visible to diagnostics but never reaches layout as a
    /// current fact (ADR-0034). Facts read after the change stay current, which
    /// is why the pass no longer has to be thrown away.
    fn retire_superseded_facts(&self, snapshot: &mut WindowSnapshot, since: u64) {
        let mut retired: HashSet<WindowId> = HashSet::new();
        for (seq, scope) in self.invalidation_log.iter().filter(|(seq, _)| *seq > since) {
            match scope {
                // An inventory change during the pass refuses the publish, so
                // there is nothing to age per fact here.
                InvalidationScope::Inventory => {}
                InvalidationScope::Application(pid) => {
                    for window in &snapshot.windows {
                        if window.pid == *pid && was_read_before(snapshot, window.id, *seq) {
                            retired.insert(window.id);
                        }
                    }
                }
                InvalidationScope::Window(window_id) => {
                    if was_read_before(snapshot, *window_id, *seq) {
                        retired.insert(*window_id);
                    }
                }
            }
        }
        for window_id in retired {
            snapshot.facts_by_window.remove(&window_id);
            snapshot.facts_read_seq.remove(&window_id);
        }
    }

    /// Advance the ledger, age every inventory window and rebuild the
    /// diagnostic projection for one accepted generation.
    ///
    /// The inventory read succeeded, so its absences are facts: a WindowID no
    /// longer in the inventory is deleted, and a WindowID now owned by another
    /// PID is treated as reuse and dropped rather than inheriting the previous
    /// window's title and frame. Everything this generation did not re-read is
    /// retained at its recorded generation.
    fn refresh_retained_facts(&mut self, generation: u64, snapshot: &mut WindowSnapshot) {
        let inventory: HashMap<WindowId, ProcessId> = snapshot
            .windows
            .iter()
            .map(|window| (window.id, window.pid))
            .collect();

        let mut ledger = HashMap::with_capacity(inventory.len());
        for (window_id, pid) in &inventory {
            if let Some(facts) = snapshot.facts_by_window.get(window_id) {
                ledger.insert(
                    *window_id,
                    RetainedWindowFacts {
                        pid: *pid,
                        facts: facts.clone(),
                        read_generation: generation,
                    },
                );
            } else if let Some(previous) = self.retained_window_facts.get(window_id) {
                // Same WindowID, same owner: the generation simply did not
                // enumerate it. A different owner means the system reused the
                // ID, which is not the same window.
                if previous.pid == *pid {
                    ledger.insert(*window_id, previous.clone());
                }
            }
        }
        // Replacing wholesale is what prunes: anything absent from the ledger
        // is absent from the successful inventory.
        self.retained_window_facts = ledger;

        snapshot.facts_age_by_window.clear();
        let mut projection = HashMap::with_capacity(self.retained_window_facts.len());
        for window in &snapshot.windows {
            let Some(retained) = self.retained_window_facts.get(&window.id) else {
                continue;
            };
            let facts_age = if snapshot.facts_by_window.contains_key(&window.id) {
                WindowFactAge::Current { generation }
            } else {
                WindowFactAge::Retained {
                    generation: retained.read_generation,
                }
            };
            snapshot.facts_age_by_window.insert(window.id, facts_age);
            let hidden = snapshot
                .hidden_by_pid
                .get(&window.pid)
                .copied()
                .unwrap_or(false);
            projection.insert(
                window.id,
                RecentWindowFact {
                    frame: retained.facts.frame,
                    is_full_screen: retained.facts.is_full_screen,
                    snapshot: RecentWindowSnapshot {
                        // Inventory and AppKit fields are refreshed from this
                        // generation; only the Accessibility fields can be old.
                        pid: window.pid,
                        app_name: window.app_name.clone(),
                        title: retained.facts.title.clone(),
                        frame: retained.facts.frame,
                        is_on_screen: window.is_on_screen,
                        is_minimized: retained.facts.is_minimized,
                        is_hidden: hidden,
                        facts_age,
                    },
                },
            );
        }
        self.recent_window_facts = projection;
    }
}

fn was_read_before(snapshot: &WindowSnapshot, window_id: WindowId, seq: u64) -> bool {
    snapshot
        .facts_read_seq
        .get(&window_id)
        .is_some_and(|read| *read < seq)
}
