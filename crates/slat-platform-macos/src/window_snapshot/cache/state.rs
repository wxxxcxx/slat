use crate::accessibility::AXWindowFacts;
use crate::window_snapshot::types::{
    FocusedWindowSnapshot, InvalidationScope, RecentFocusedWindow, RecentWindowFact,
    RefreshRequest, WindowSnapshot,
};
use slat_platform_api::legacy::{ProcessId, ReadError, Window, WindowId};
use std::collections::HashMap;
use std::sync::Arc;

/// One window's Accessibility facts and the generation that read them.
///
/// This is the ledger ADR-0034 makes the only per-WindowID record of retained
/// facts: it advances only on an accepted generation, never on a failed one,
/// and its `pid` lets the publisher recognise a WindowID the system reused.
#[derive(Debug, Clone)]
pub(in crate::window_snapshot) struct RetainedWindowFacts {
    pub(super) pid: ProcessId,
    pub(super) facts: AXWindowFacts,
    pub(in crate::window_snapshot) read_generation: u64,
}

#[derive(Debug, Default)]
pub(in crate::window_snapshot) struct SnapshotCacheState {
    pub(in crate::window_snapshot) snapshot: Option<Arc<WindowSnapshot>>,
    /// Retained-fact ledger, keyed by WindowID.
    pub(in crate::window_snapshot) retained_window_facts: HashMap<WindowId, RetainedWindowFacts>,
    /// Projection of the ledger refreshed from the newest accepted
    /// generation's inventory. Kept separately so a failed generation, whose
    /// inventory is empty, cannot erase facts the user can still see.
    pub(super) recent_window_facts: HashMap<WindowId, RecentWindowFact>,
    pub(super) recent_focused: Option<RecentFocusedWindow>,
    /// Sequence of the newest focus read whose result was adopted. Sequences
    /// are handed out when a read *starts*, so a slower, older read cannot
    /// overwrite a newer answer that already landed.
    adopted_focus_read_seq: u64,
    next_focus_read_seq: u64,
    /// Every invalidation, whatever its scope. A generation whose facts were
    /// read before the newest entry is not the newest possible answer, so the
    /// Engine Loop still waits for the next one (see [`Self::prepare`]).
    pub(super) latest_invalidation: u64,
    /// The newest invalidation whose scope can change the *inventory*: a Space
    /// or display change, or an application whose window set changed. Only
    /// these make a published generation unreadable, because only these can
    /// make a window exist or vanish behind the reader's back.
    pub(super) latest_inventory_invalidation: u64,
    /// Invalidations that arrived since the in-flight generation was
    /// scheduled, with the sequence they were assigned. Publishing uses them to
    /// retire the facts that were read before the change instead of throwing
    /// away the whole generation.
    pub(super) invalidation_log: Vec<(u64, InvalidationScope)>,
    next_request: u64,
    pub(super) in_flight: Option<RefreshRequest>,
    pub(super) completed_request: u64,
    pub(super) completed_invalidation: u64,
    pub(super) completed_inventory_invalidation: u64,
    consumed_request: u64,
}

impl SnapshotCacheState {
    pub(in crate::window_snapshot) fn schedule_refresh(&mut self) {
        if self.in_flight.is_none() {
            self.next_request += 1;
            self.in_flight = Some(RefreshRequest {
                id: self.next_request,
                invalidation_epoch: self.latest_invalidation,
                inventory_invalidation_epoch: self.latest_inventory_invalidation,
            });
            // Everything already recorded is covered by this request's epochs;
            // only changes that arrive while the pass runs matter to publish.
            self.invalidation_log.clear();
        }
    }

    pub(in crate::window_snapshot) fn prepare(&mut self) -> Option<Arc<WindowSnapshot>> {
        let has_fresh_unconsumed = self.snapshot.is_some()
            && self.completed_request > self.consumed_request
            && self.completed_invalidation >= self.latest_invalidation;
        if has_fresh_unconsumed {
            return self.snapshot.clone();
        }
        self.schedule_refresh();
        None
    }

    pub(in crate::window_snapshot) fn invalidate(&mut self, scope: InvalidationScope) {
        self.latest_invalidation += 1;
        if scope.changes_inventory() {
            self.latest_inventory_invalidation = self.latest_invalidation;
        }
        self.invalidation_log
            .push((self.latest_invalidation, scope));
        self.schedule_refresh();
    }

    pub(in crate::window_snapshot) fn consume(&mut self) {
        self.consumed_request = self.completed_request;
    }

    pub(super) fn valid_snapshot(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(ReadError::Unavailable(
                "AX window snapshot is warming".into(),
            ));
        };
        if self.completed_inventory_invalidation < self.latest_inventory_invalidation {
            return Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ));
        }
        Ok(Arc::clone(snapshot))
    }

    pub(in crate::window_snapshot) fn current(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        self.valid_snapshot()?.as_result()
    }

    pub(in crate::window_snapshot) fn next_refresh(&self) -> Option<RefreshRequest> {
        self.in_flight
    }

    pub(in crate::window_snapshot) fn recent_window_fact(
        &self,
        window_id: WindowId,
    ) -> Option<RecentWindowFact> {
        self.recent_window_facts.get(&window_id).cloned()
    }

    pub(in crate::window_snapshot) fn recent_focused_window(&self) -> Option<RecentFocusedWindow> {
        self.recent_focused.clone()
    }

    /// Reserve the ordering sequence for one focus read.
    ///
    /// Call this *before* the AX read. Only the moment a read starts orders it
    /// against another reader; a sequence taken while writing the result back
    /// would order the writes, not the facts they carry.
    pub(in crate::window_snapshot) fn reserve_focus_read_seq(&mut self) -> u64 {
        self.next_focus_read_seq += 1;
        self.next_focus_read_seq
    }

    /// Adopt one focus read unless the retained fact already came from a read
    /// that started later. A rejected result is dropped rather than queued:
    /// the retained fact stays as the newer read left it, and the next read
    /// reports the focus that is current by then.
    pub(in crate::window_snapshot) fn replace_recent_focused(
        &mut self,
        focused: Option<RecentFocusedWindow>,
        seq: u64,
    ) {
        if seq < self.adopted_focus_read_seq {
            return;
        }
        self.adopted_focus_read_seq = seq;
        self.recent_focused = focused;
    }

    pub(in crate::window_snapshot) fn replace_focused(
        &mut self,
        focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
        seq: u64,
    ) {
        match focused {
            Ok(Some(focused)) => self.replace_recent_focused(
                Some(RecentFocusedWindow {
                    window: Window {
                        id: focused.window_id,
                        pid: focused.pid,
                        app_name: None,
                        layer: slat_platform_api::legacy::WindowLayer::Normal,
                        is_on_screen: true,
                        snapshot: None,
                        cg_bounds: None,
                    },
                    facts: focused.facts,
                    hidden: false,
                }),
                seq,
            ),
            Ok(None) => self.replace_recent_focused(None, seq),
            // A failed read is a missing fact, not an empty one: keep the
            // retained fact and let the next read report the focus.
            Err(_) => {}
        }
    }

    pub(in crate::window_snapshot) fn abandon_stale_refresh(&mut self) {
        self.in_flight = None;
        self.schedule_refresh();
    }

    pub(super) fn current_invalidation_seq(&self) -> u64 {
        self.latest_invalidation
    }
}
