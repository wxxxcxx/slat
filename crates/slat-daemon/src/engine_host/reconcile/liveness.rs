//! Window liveness from one WindowServer batch read (Item #137 ticket 137b).
//!
//! A window that disappears is normally found by the membership reconcile's
//! difference against the Accessibility inventory. That inventory lags: an
//! `AXUIElementDestroyed` fact invalidates the whole generation, so removal and
//! the survivors' refill wait for a pass that can read it again. The
//! WindowServer itself answers in one batched IPC without a snapshot
//! generation, so this poll asks it directly and evicts the windows it omits.
//!
//! The poll is a pure eviction: it never writes, parks or animates anything.
//! It marks `WindowVanished`, so the next reconcile runs with the `WindowGone`
//! origin and reflows the survivors' freed space (ADR-0011 amendment
//! 2026-12-06).
//!
//! A failed read is a missing fact, never evidence of death: the poll returns
//! without evicting anything and the AX inventory stays the only judge.

use super::*;
use std::time::{Duration, Instant};

/// How often the WindowServer is asked whether every managed window still
/// exists. Well below the AX snapshot lag this poll exists to cover, and one
/// batched IPC per interval, so a converged engine pays almost nothing.
pub(in crate::engine_host) const LIVENESS_POLL_INTERVAL: Duration = Duration::from_millis(200);

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Evict the managed windows the WindowServer no longer lists, at most
    /// once per [`LIVENESS_POLL_INTERVAL`].
    ///
    /// Runs before the reconcile gate: a window the compositor already forgot
    /// must not wait for the Accessibility snapshot generation to recover, nor
    /// for a pass that reads it.
    pub(in crate::engine_host) fn poll_window_liveness_if_due(&mut self, now: Instant) {
        let due = self
            .last_liveness_poll
            .is_none_or(|last| now.duration_since(last) >= LIVENESS_POLL_INTERVAL);
        if !due {
            return;
        }
        // A fixture's fake windows are nowhere on the real WindowServer, so
        // this read would evict the fixture's entire tree mid-case. The e2e
        // rig seeds the answer before the first tick; both builds gate it.
        #[cfg(debug_assertions)]
        if self.e2e_fake_desktop() {
            return;
        }
        self.last_liveness_poll = Some(now);
        let managed = self.spaces.managed_window_ids();
        if managed.is_empty() {
            return;
        }
        // A failed batch read says nothing about which windows exist. Keep the
        // accessibility inventory as the only judge until the next interval.
        let managed_surfaces = managed
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect::<Vec<_>>();
        let Ok(alive_windows) = self.desktop.window_server_windows(&managed_surfaces) else {
            return;
        };
        let alive = alive_windows
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<WindowId>>();
        let dead = managed
            .into_iter()
            .filter(|logical| {
                let Some(surface) = self.active_surface(*logical) else {
                    return true;
                };
                if self.identity.is_retired_surface(surface) {
                    return false;
                }
                !alive.contains(&surface)
            })
            .collect::<Vec<_>>();
        // Reuse the same batched `CGWindowList` read (`alive_windows` already
        // carries `cg_bounds`) for desired-state geometry diff — zero extra IPC.
        // Step 1 runs in shadow mode alongside EchoLedger.
        self.diff_managed_window_bounds(&alive_windows, true);
        if dead.is_empty() {
            return;
        }
        for window_id in &dead {
            if let Some(surface) = self.active_surface(*window_id) {
                self.write_confirmer.forget(surface);
                self.desired_ledger.forget(surface);
            }
            self.evict_dead_window(*window_id);
        }
        // Covers and frame timelines for a window the tree no longer holds
        // must go in the same tick: nothing else will visit them (ticket 06).
        self.retain_managed_standins();
        // The survivors refill through a `WindowGone` pass, exactly as after a
        // removal the AX inventory reported.
        self.scheduler
            .mark_dirty(slat_domain::DirtyReason::WindowVanished);
        self.report_state_transition("window liveness", "count", dead.len().to_string());
    }

    /// Drop one window from the Known Space that holds it. Nothing else about
    /// the window is touched here: the covers, frame timelines and animations
    /// fall to [`Self::retain_managed_standins`] once the whole batch is
    /// evicted.
    fn evict_dead_window(&mut self, logical: LogicalWindowId) {
        if let Some(space) = self.spaces.window_space(logical) {
            self.spaces.remove_from_space(space, logical);
        }
    }
}
