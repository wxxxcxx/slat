//! `EngineHost` integration for the write settlement confirmer and
//! desired-state ledger.

use super::{DesiredDiff, DesiredWindowKind};
use crate::engine_host::{EngineDesktop, EngineHost};
use slat_domain::{DiagnosticsReporting, LogicalWindowId, Rect, Window, WindowId, WindowWriting};
use slat_platform::PendingWrite;
use std::collections::{BTreeMap, BTreeSet};

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Classify a managed logical window for the desired-state ledger.
    pub(in crate::engine_host) fn desired_window_kind_for(
        &self,
        logical: LogicalWindowId,
    ) -> DesiredWindowKind {
        let is_floating = self
            .spaces
            .window_space(logical)
            .and_then(|space| self.spaces.view(space))
            .is_some_and(|view| view.floating_layer().contains(logical));
        if is_floating {
            return DesiredWindowKind::Floating;
        }
        if self.spaces.parks_real_window(logical) {
            return DesiredWindowKind::Parked;
        }
        DesiredWindowKind::Tiled
    }

    /// Submit one or more completed AX writes to the platform settlement
    /// confirmer.
    pub(in crate::engine_host) fn submit_desired_writes(
        &mut self,
        writes: &[(WindowId, Option<Rect>, Rect, DesiredWindowKind, bool)],
    ) {
        if writes.is_empty() {
            return;
        }
        let mut batch = Vec::with_capacity(writes.len());
        for &(surface, before, target, kind, constrained) in writes {
            self.desired_ledger.note_pending_kind(surface, None, kind);
            batch.push(PendingWrite {
                window_id: surface,
                before,
                target,
                constrained,
            });
        }
        if !batch.is_empty() {
            self.write_confirmer.submit(batch);
        }
    }

    /// Submit writes from a `LayoutPassReport` (tiled, parked, or constrained)
    /// into the settlement confirmer.
    pub(in crate::engine_host) fn submit_pass_writes_for_settlement(
        &mut self,
        report: &slat_domain::LayoutPassReport,
    ) {
        let mut writes = Vec::new();
        for result in &report.window_results {
            if !matches!(result.status, slat_domain::LayoutWindowStatus::Written(_)) {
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

    /// Drive one tick of the platform write-settlement state machine using a
    /// single batched WindowServer bounds read.
    pub(in crate::engine_host) fn advance_write_settlement(&mut self) {
        if self.write_confirmer.is_empty() {
            return;
        }
        #[cfg(debug_assertions)]
        if self.e2e_fake_desktop() {
            return;
        }
        let pending_ids = self.write_confirmer.pending_window_ids();
        let Ok(windows) = self.desktop.window_server_windows(&pending_ids) else {
            return;
        };
        let observed = windows
            .into_iter()
            .filter_map(|w| w.cg_bounds.map(|b| (w.id, b)))
            .collect::<BTreeMap<WindowId, Rect>>();
        let settled = self.write_confirmer.advance(&observed);
        for item in settled {
            let fallback_kind = self
                .logical_for_surface(item.window_id)
                .map(|logical| self.desired_window_kind_for(logical))
                .unwrap_or(DesiredWindowKind::Tiled);
            self.desired_ledger
                .record_settled(item.window_id, item.outcome, fallback_kind);
            self.shadow_stats
                .record_settlement(item.outcome, item.rounds);
        }
    }

    /// Pre-snapshot reconcile fast path (Step 4): when a dirty mark carries
    /// only geometry reasons (`WindowMoved` / `WindowResized`), check whether
    /// every managed window's WindowServer `cg_bounds` already matches its
    /// confirmed desired-state entry. If all match (and no writes are pending
    /// or unstable), the engine can skip both `prepare_window_snapshot()` and
    /// `sync_windows()` completely.
    ///
    /// Fail-closed: any missing window, unreadable bounds, untracked managed
    /// window, pending write, or unstable entry returns `false` so the full
    /// reconcile runs.
    pub(in crate::engine_host) fn can_short_circuit_geometry_reconcile(
        &self,
        mark: &slat_domain::DirtyMark,
    ) -> bool {
        let geometry_only = mark.reasons().all(|reason| {
            matches!(
                reason,
                slat_domain::DirtyReason::WindowMoved | slat_domain::DirtyReason::WindowResized
            )
        });
        if !geometry_only
            || !self.desktop_io_enabled
            || !self.facts.effective_tiling_enabled()
            || !self.write_confirmer.is_empty()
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
            let Some(entry) = self.desired_ledger.entry(surface) else {
                return false;
            };
            if entry.suspended_unstable.is_some() {
                return false;
            }
            if !slat_domain::rectangles_within_tolerance(entry.frame, observed) {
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

    /// Compare a batched WindowServer bounds snapshot (already fetched by
    /// `poll_window_liveness_if_due` or an immediate wakeup) against the
    /// desired-state ledger.
    ///
    /// Drifts on tiled or parked windows mark `DirtyReason::WindowMoved` and
    /// `mark_overlay_stack_dirty()`. Floating-window moves update the desired
    /// frame and mark `mark_overlay_stack_dirty()` without scheduling a tiling
    /// pullback.
    pub(in crate::engine_host) fn diff_managed_window_bounds(
        &mut self,
        alive_windows: &[Window],
    ) -> bool {
        let active_surfaces = alive_windows
            .iter()
            .filter(|w| !self.desired_ledger.is_own_process(w.pid))
            .map(|w| w.id)
            .collect::<BTreeSet<_>>();
        self.desired_ledger.retain_surfaces(&active_surfaces);

        let mut any_drift = false;
        let mut any_floating_moved = false;

        for window in alive_windows {
            if self.desired_ledger.is_own_process(window.pid) {
                continue;
            }
            let Some(observed) = window.cg_bounds else {
                continue;
            };
            // Skip windows mid-interpolation (un-covered frame animations)
            // just like `has_active_stand_in_flights()` skips the poll.
            if self.has_frame_animation_for(window.id) {
                continue;
            }
            let is_pending = self.write_confirmer.is_pending(window.id);
            let Some(logical) = self.logical_for_surface(window.id) else {
                continue;
            };
            let kind = self.desired_window_kind_for(logical);
            // Seed managed windows that were adopted without needing a write
            // (e.g., floating windows or already-aligned tiled windows).
            if !is_pending && self.desired_ledger.entry(window.id).is_none() {
                self.desired_ledger
                    .seed_if_absent(window.id, window.pid, observed, kind);
                continue;
            }

            match self
                .desired_ledger
                .diff_window(window.id, observed, is_pending)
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
                | DesiredDiff::Matched => {}
            }
        }

        if any_drift {
            self.mark_overlay_stack_dirty();
            self.scheduler
                .mark_dirty(slat_domain::DirtyReason::WindowMoved);
        } else if any_floating_moved {
            self.mark_overlay_stack_dirty();
        }
        any_drift
    }
}
