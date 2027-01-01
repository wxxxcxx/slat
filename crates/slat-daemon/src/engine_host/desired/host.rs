//! `EngineHost` integration for the engine-owned write settlement confirmer
//! and desired-state ledger.
use slat_platform_api::legacy::KnownSpacesExt;

use crate::engine_host::{EngineDesktop, EngineHost};
use slat_core::{Rect, WindowId};
use slat_engine::{DesiredDiff, LedgerWindowKind, PendingWrite};
use slat_platform_api::PlatformWindow;
use slat_platform_api::legacy::{DiagnosticsReporting, LogicalWindowId, Window, WindowWriting};
use std::collections::{BTreeMap, BTreeSet};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// The opaque platform handle for a daemon surface. The identity registry
    /// is the only translation point between the daemon and the engine.
    pub(in crate::engine_host) fn platform_window(&self, surface: WindowId) -> PlatformWindow {
        self.identity.platform_window(surface)
    }

    #[cfg(test)]
    fn surface_of(&self, handle: PlatformWindow) -> Option<WindowId> {
        self.identity.surface_for_platform_window(handle)
    }

    /// Classify a managed logical window for the desired-state ledger.
    pub(in crate::engine_host) fn desired_window_kind_for(
        &self,
        logical: LogicalWindowId,
    ) -> LedgerWindowKind {
        let is_floating = self
            .spaces
            .window_space(logical)
            .and_then(|space| self.spaces.view(space))
            .is_some_and(|view| view.floating_layer().contains(logical));
        if is_floating {
            return LedgerWindowKind::Floating;
        }
        if self.spaces.parks_real_window(logical) {
            return LedgerWindowKind::Parked;
        }
        LedgerWindowKind::Tiled
    }

    /// Submit one or more completed AX writes to the platform settlement
    /// confirmer.
    pub(in crate::engine_host) fn submit_desired_writes(
        &mut self,
        writes: &[(WindowId, Option<Rect>, Rect, LedgerWindowKind, bool)],
    ) {
        if writes.is_empty() || self.engine_writes_geometry {
            // When the engine owns geometry writes, its own `place` calls
            // submit the matching pending writes; a legacy submission here
            // would leave an unpaired pending entry when the write was only
            // captured as desired state.
            return;
        }
        let mut batch = Vec::with_capacity(writes.len());
        for &(surface, before, target, kind, constrained) in writes {
            let handle = self.platform_window(surface);
            self.engine
                .ledger_mut()
                .note_pending_kind(handle, None, kind);
            batch.push(PendingWrite {
                window: handle,
                before,
                target,
                constrained,
            });
        }
        if !batch.is_empty() {
            self.engine.submit_writes(batch);
        }
    }

    /// Submit writes from a `LayoutPassReport` (tiled, parked, or constrained)
    /// into the settlement confirmer.
    pub(in crate::engine_host) fn submit_pass_writes_for_settlement(
        &mut self,
        report: &slat_platform_api::legacy::LayoutPassReport,
    ) {
        let mut writes = Vec::new();
        for result in &report.window_results {
            if !matches!(
                result.status,
                slat_platform_api::legacy::LayoutWindowStatus::Written(_)
            ) {
                continue;
            }
            let Some(surface) = self.active_surface(result.window_id) else {
                continue;
            };
            let kind = self.desired_window_kind_for(result.window_id);
            writes.push((
                surface,
                result.transition.from,
                result.transition.to,
                kind,
                false,
            ));
        }
        self.submit_desired_writes(&writes);
    }

    /// Fold settlements resolved by the last `observe` into the telemetry
    /// counters.
    pub(in crate::engine_host) fn record_engine_settlements(&mut self) {
        let settled = self.engine.take_settled();
        for item in settled {
            self.shadow_stats
                .record_settlement(item.outcome, item.rounds);
        }
    }

    pub(in crate::engine_host) fn forget_desired_tracking(&mut self, surface: WindowId) {
        let handle = self.platform_window(surface);
        self.engine.confirmer_mut().forget(handle);
        self.engine.ledger_mut().forget(handle);
        self.desired_writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&surface);
    }

    /// Drop the ordered prelude legs every captured target carried once the
    /// engine convergence phase has issued them. The current target stays so
    /// floating and memory fallbacks keep their latest desired frame.
    pub(in crate::engine_host) fn clear_desired_write_legs(&self) {
        let mut buffer = self
            .desired_writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for write in buffer.values_mut() {
            write.write_legs.clear();
        }
    }

    /// Remove background Space pre-layout targets once their compositor
    /// readback finalized; a visible or lifecycle target is left alone.
    pub(in crate::engine_host) fn clear_background_desired_writes(
        &self,
        surfaces: impl IntoIterator<Item = WindowId>,
    ) {
        let mut buffer = self
            .desired_writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for surface in surfaces {
            if buffer.get(&surface).is_some_and(|write| write.background) {
                buffer.remove(&surface);
            }
        }
    }

    /// Issue every captured geometry target through the engine's convergence
    /// phase at `now`. Used by command and pointer entry points so their
    /// writes (and the live readback that judges them) still land inside the
    /// same call; the engine's own converge owns the tick path.
    pub(in crate::engine_host) fn converge_desired_geometry_at(&mut self, now: std::time::Instant) {
        if !self.engine_writes_geometry {
            return;
        }
        let desired = self.derive_desired_state();
        let report = self.engine.converge(now, &desired);
        self.converged = report.converged;
        self.clear_desired_write_legs();
        self.sync_presentation_state(now);
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn pending_writes_empty(&self) -> bool {
        self.engine.confirmer().is_empty()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn write_is_pending(&self, surface: WindowId) -> bool {
        self.engine
            .confirmer()
            .is_pending(self.platform_window(surface))
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn pending_write_surfaces(&self) -> Vec<WindowId> {
        self.engine
            .confirmer()
            .pending_window_ids()
            .into_iter()
            .filter_map(|handle| self.surface_of(handle))
            .collect()
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn desired_entry(
        &self,
        surface: WindowId,
    ) -> Option<&slat_engine::DesiredEntry> {
        self.engine.ledger().entry(self.platform_window(surface))
    }

    /// Pre-snapshot reconcile fast path (Step 4): when a dirty mark carries
    /// only geometry reasons (`WindowMoved` / `WindowResized`), check whether
    /// every managed window's WindowServer `cg_bounds` already matches its
    /// confirmed desired-state entry. If all match (and no writes are pending
    /// or unstable), the engine can skip both `prepare_window_snapshot()` and
    /// `sync_windows()` completely.
    pub(in crate::engine_host) fn can_short_circuit_geometry_reconcile(
        &self,
        mark: &slat_engine::DirtyMark,
    ) -> bool {
        let geometry_only = mark.reasons().all(|reason| {
            matches!(
                reason,
                slat_engine::DirtyReason::WindowMoved | slat_engine::DirtyReason::WindowResized
            )
        });
        if !geometry_only
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || !self.engine.confirmer().is_empty()
        {
            return false;
        }
        #[cfg(debug_assertions)]
        if self.e2e_fake_desktop() {
            return false;
        }
        let managed = self.spaces.managed_window_ids();
        if managed.is_empty() {
            return false;
        }
        let mut managed_surfaces = Vec::with_capacity(managed.len());
        for logical in managed {
            let Some(surface) = self.active_surface(logical) else {
                return false;
            };
            managed_surfaces.push(surface);
        }
        let Ok(alive_windows) = self.desktop.window_server_windows(&managed_surfaces) else {
            return false;
        };
        let observed_by_id = alive_windows
            .into_iter()
            .filter_map(|w| w.cg_bounds.map(|b| (w.id, b)))
            .collect::<BTreeMap<WindowId, Rect>>();
        for surface in managed_surfaces {
            let Some(&observed) = observed_by_id.get(&surface) else {
                return false;
            };
            let handle = self.platform_window(surface);
            let Some(entry) = self.engine.ledger().entry(handle) else {
                return false;
            };
            if entry.suspended_unstable.is_some() {
                return false;
            }
            if !slat_platform_api::legacy::rectangles_within_tolerance(entry.frame, observed) {
                return false;
            }
        }
        true
    }

    /// Trigger an immediate batched WindowServer bounds read and desired-state
    /// diff outside the 200 ms cadence (used on `MouseUp`, focus change, app
    /// activation, Space switch, and command completion).
    pub(in crate::engine_host) fn poll_geometry_diff_now(&mut self) -> bool {
        if !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || self.has_active_stand_in_flights()
        {
            return false;
        }
        #[cfg(debug_assertions)]
        if self.e2e_fake_desktop() {
            return false;
        }
        let managed = self.spaces.managed_window_ids();
        if managed.is_empty() {
            return false;
        }
        let managed_surfaces = managed
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect::<Vec<_>>();
        let Ok(alive_windows) = self.desktop.window_server_windows(&managed_surfaces) else {
            return false;
        };
        self.diff_managed_window_bounds(&alive_windows)
    }

    /// Compare a batched WindowServer bounds snapshot against the desired-state
    /// ledger.
    pub(in crate::engine_host) fn diff_managed_window_bounds(
        &mut self,
        alive_windows: &[Window],
    ) -> bool {
        let active_surfaces = alive_windows
            .iter()
            .filter(|w| !self.engine.ledger().is_own_process(w.pid))
            .map(|w| self.platform_window(w.id))
            .collect::<BTreeSet<_>>();
        self.engine.ledger_mut().retain_windows(&active_surfaces);

        let mut any_drift = false;
        let mut any_floating_moved = false;

        for window in alive_windows {
            if self.engine.ledger().is_own_process(window.pid) {
                continue;
            }
            let Some(observed) = window.cg_bounds else {
                continue;
            };
            if self.has_frame_animation_for(window.id) {
                continue;
            }
            let handle = self.platform_window(window.id);
            let is_pending = self.engine.confirmer().is_pending(handle);
            let Some(logical) = self.logical_for_surface(window.id) else {
                continue;
            };
            let kind = self.desired_window_kind_for(logical);
            if !is_pending && self.engine.ledger().entry(handle).is_none() {
                self.engine
                    .ledger_mut()
                    .seed_if_absent(handle, window.pid, observed, kind);
                continue;
            }
            match self
                .engine
                .ledger_mut()
                .diff_window(handle, observed, is_pending)
            {
                DesiredDiff::Drifted { last_outcome, .. } => {
                    any_drift = true;
                    self.shadow_stats.record_poll_drift(last_outcome);
                }
                DesiredDiff::FloatingAccepted { .. } => {
                    any_floating_moved = true;
                }
                DesiredDiff::SkippedPending
                | DesiredDiff::Untracked
                | DesiredDiff::SkippedUnstable
                | DesiredDiff::ResumedStable { .. }
                | DesiredDiff::DriftSuppressed { .. }
                | DesiredDiff::Matched => {}
            }
        }

        if any_drift {
            self.mark_overlay_stack_dirty();
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::WindowMoved);
        } else if any_floating_moved {
            self.mark_overlay_stack_dirty();
        }
        any_drift
    }
}
