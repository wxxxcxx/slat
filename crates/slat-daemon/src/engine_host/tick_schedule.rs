//! Deadline queries and dirty classification for the single tick scheduler.

use super::reconcile::{NATIVE_PRESS_OVERDUE_AFTER, RETIRED_SURFACE_TTL, VANISHED_SURFACE_TTL};
use super::*;
use slat_platform_api::Platform;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// The convergence engine's earliest deadline (frame timeline and the
    /// platform primitive's own deadline).
    pub(crate) fn engine_next_deadline(&self) -> Option<Instant> {
        self.engine.next_deadline()
    }

    /// The platform primitive's own deadline, reported separately to the
    /// scheduler so `min(engine, platform)` stays explicit.
    pub(crate) fn platform_next_deadline(&self) -> Option<Instant> {
        self.engine.platform().next_deadline()
    }

    /// The earliest A-group daemon state-machine deadline at `now`.
    pub(crate) fn host_next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut deadline: Option<Instant> = None;
        let mut consider = |candidate: Option<Instant>| {
            if let Some(candidate) = candidate {
                deadline = Some(deadline.map_or(candidate, |current| current.min(candidate)));
            }
        };
        consider(self.identity.next_retired_deadline(RETIRED_SURFACE_TTL));
        consider(
            self.vanished_surfaces
                .values()
                .map(|at| *at + VANISHED_SURFACE_TTL)
                .min(),
        );
        consider(self.handover_tracker.next_deadline());
        consider(self.liveness_poll_deadline(now));
        consider(
            self.appeared_write_confirmations
                .values()
                .map(|confirmation| confirmation.due)
                .min(),
        );
        consider(self.overlay_reveal.next_deadline());
        consider(self.control_grace.next_deadline());
        if self.desktop_io_enabled {
            consider(Some(self.session_poll.next_deadline(now)));
        }
        consider(self.floating_settle_deadline());
        consider(self.bg_pipeline.next_deadline());
        consider(self.standins.snapshot_next_deadline(now));
        if !self.native_press_reported_overdue {
            consider(
                self.native_press
                    .map(|press| press.started_at + NATIVE_PRESS_OVERDUE_AFTER),
            );
        }
        consider(self.frame_animation_deadline());
        deadline
    }

    fn liveness_poll_deadline(&self, now: Instant) -> Option<Instant> {
        #[cfg(debug_assertions)]
        if self.e2e_fake_desktop() {
            return None;
        }
        if self.spaces.managed_window_ids().is_empty() {
            return None;
        }
        Some(
            self.last_liveness_poll
                .map_or(now, |last| last + reconcile::LIVENESS_POLL_INTERVAL),
        )
    }

    /// Whether the host owes continuous loop-Hz work at `now`: an unflushed
    /// dirty mark or closed gate, a non-converged engine, a pending floating
    /// settle, or ready background Space work.
    pub(crate) fn is_tick_dirty(&self, now: Instant) -> bool {
        !self.converged
            || self.scheduler.has_pending_work()
            || self.floating_settle_deadline().is_some()
            || self.bg_pipeline.has_ready_work(now)
    }
}
