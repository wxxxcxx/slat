//! The stand-in half of the Frame Animation timeline (ADR-0046 as amended by
//! Item #155).
//!
//! A Snapshot Proxy is Spool's own `NSWindow`, so it needs no AX write and no
//! end-check readback: the engine interpolates its frame on the same tick,
//! with the same [`FrameAnimationSpec`], and writes it with one direct
//! `setFrame`. That is what makes a seam's two sides move as one motion —
//! previously the real window followed the engine's 220 ms timeline while the
//! stand-in followed an AppKit animation of its own.
//!
//! The identity semantics are untouched: who the cover substitutes, when the
//! endpoint switches and the cover/landing order all stay in
//! `spool_domain::NativeAnim` and its callers. This module only owns how the
//! cover moves.

use super::*;
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Start one stand-in's frame timeline, or retarget the one in flight.
    ///
    /// `from` is the episode's pre-animation frame; a readable cover frame
    /// wins over it, because the platform's own window is the truth about
    /// where the cover currently sits (a retarget must not rewind the cover).
    pub(in crate::engine_host) fn start_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        now: Instant,
    ) {
        // Record the endpoint before the first frame moves: a `present` at
        // this rect is the episode's own bookkeeping and must not re-frame
        // the cover (ADR-0044 §2, 2026-12-04 Amendment adjudication 4).
        self.standins.begin_stand_in_frame_timeline(window_id, to);
        // A retarget starts from where the stand-in visually is: the
        // platform's own window frame is the truth; without it the last frame
        // this timeline wrote is the fallback, then the flight's origin.
        let from = self
            .standins
            .standin_window_frame(window_id)
            .or_else(|| {
                self.frame_animator
                    .stand_ins
                    .get(&window_id)
                    .map(|running| running.last_written)
            })
            .unwrap_or(from);
        if frame_write_axes(from, to).is_none() {
            // Already on the target: nothing to animate, and the landing is
            // due now, exactly like a real window whose write is a no-op.
            self.standins.end_stand_in_frame_timeline(window_id);
            self.presentation.notify_animation_completed(window_id);
            return;
        }
        self.frame_animator.stand_ins.insert(
            window_id,
            StandInFrameAnimation {
                from,
                to,
                start: now,
                last_written: from,
            },
        );
    }

    /// One stand-in sits on its target and its timeline is over: hand the
    /// landing back to the presentation, which the loop boundary turns into
    /// the queued landing. No frame write happens here.
    pub(super) fn finish_stand_in_frame_animation(&mut self, window_id: LogicalWindowId) {
        if self.frame_animator.stand_ins.remove(&window_id).is_none() {
            return;
        }
        self.standins.end_stand_in_frame_timeline(window_id);
        // The cover is on its endpoint. A Maximize cover flight owning this
        // window hands the identity over in this same tick (Item #167): the
        // real window is written onto the frame the cover already occupies
        // and the cover leaves, so the user never sees a cover sitting still
        // before its window appears.
        self.land_maximize_cover_flight(window_id);
        // A finished timeline is a landing request: the flight's own landing
        // (or its resident completion) is due. A resident endpoint settles in
        // Resident style; a landing is written by the loop-boundary drain.
        if self.presentation.notify_animation_completed(window_id)
            == spool_domain::CompletionDisposition::Resident
        {
            self.standins
                .set_mode(window_id, spool_domain::StandInMode::Resident);
        }
    }

    /// Drop a stand-in's timeline (an interruption class that owes one
    /// window). The cover stays where its last frame put it, and no landing
    /// is requested: the interruption classes resolve the flight themselves
    /// (`presentation.interrupt`), and a completion here would land a window
    /// whose target just became unreachable.
    pub(in crate::engine_host) fn forget_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
    ) {
        if self.frame_animator.stand_ins.remove(&window_id).is_some() {
            self.standins.end_stand_in_frame_timeline(window_id);
        }
        // A stopped cover flight no longer owns an endpoint: its landing is
        // the interruption class's business from here on (Item #167).
        self.pending_maximize_cover_landings.remove(&window_id);
        self.pending_maximize_resident_standins.remove(&window_id);
        // A Maximize exit whose target flight was interrupted still owes its
        // deferred neighbours their restore, or they would stay parked with
        // no timeline left to land them (Item #196).
        self.settle_pending_maximize_exit_siblings(window_id);
    }

    /// The cover refused or lost its window mid-timeline: stop owning it, keep
    /// the failure visible, and let the landing path finish so the flight
    /// state never waits forever (ADR-0046 §4, engineering rule 5).
    pub(super) fn degrade_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
        rect: Rect,
    ) {
        if self.frame_animator.stand_ins.remove(&window_id).is_none() {
            return;
        }
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window_id).to_string());
        fields.insert("target".into(), format!("{rect:?}"));
        fields.insert("reason".into(), "stand-in frame refused".into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "frame animation degraded",
            fields,
            BTreeMap::new(),
        ));
        self.standins.end_stand_in_frame_timeline(window_id);
        // The cover no longer owns an endpoint, so its deferred landing must
        // not fire from a later timeline (Item #167).
        self.pending_maximize_cover_landings.remove(&window_id);
        // A degraded Maximize exit flight still owes its deferred neighbours
        // a restore, or they would stay parked with no endpoint left.
        self.settle_pending_maximize_exit_siblings(window_id);
        // The cover refused or vanished mid-timeline, but the flight's landing
        // still owns the real window: complete it so the landing path runs
        // instead of a flight that waits forever (engineering rule 5).
        if self.presentation.notify_animation_completed(window_id)
            == spool_domain::CompletionDisposition::Resident
        {
            self.standins
                .set_mode(window_id, spool_domain::StandInMode::Resident);
        }
    }

    /// Drop every stand-in timeline without landing (the interruption classes
    /// that owe no window). Each stopped cover is reported once so the stop
    /// stays visible.
    pub(in crate::engine_host) fn cancel_stand_in_frame_animations(&mut self, reason: &str) {
        if self.frame_animator.stand_ins.is_empty() {
            return;
        }
        let windows: Vec<LogicalWindowId> = self.frame_animator.stand_ins.keys().copied().collect();
        for window_id in &windows {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(*window_id).to_string());
            fields.insert("reason".into(), reason.to_string());
            fields.insert("side".into(), "stand-in".into());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "frame animation stopped",
                fields,
                BTreeMap::new(),
            ));
        }
        for window_id in windows {
            self.forget_stand_in_frame_animation(window_id);
        }
    }

    /// Drop the stand-in timelines whose window is not on a Visible Space.
    pub(in crate::engine_host) fn retain_stand_in_animations_in_visible_spaces(
        &mut self,
        visible_space_ids: &BTreeSet<SpaceId>,
    ) {
        let dropped: Vec<LogicalWindowId> = self
            .frame_animator
            .stand_ins
            .keys()
            .copied()
            .filter(|window_id| {
                !self
                    .spaces
                    .window_space(*window_id)
                    .is_some_and(|space| visible_space_ids.contains(&space))
            })
            .collect();
        for window_id in dropped {
            self.forget_stand_in_frame_animation(window_id);
        }
    }

    /// Drop the stand-in timelines of windows that left management.
    pub(in crate::engine_host) fn retain_stand_in_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        let dropped: Vec<LogicalWindowId> = self
            .frame_animator
            .stand_ins
            .keys()
            .copied()
            .filter(|window_id| !keep.contains(window_id))
            .collect();
        for window_id in dropped {
            self.forget_stand_in_frame_animation(window_id);
        }
    }

    /// Test seam: the in-flight stand-in timeline of one window.
    #[cfg(test)]
    pub(in crate::engine_host) fn stand_in_frame_animation(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<StandInFrameAnimation> {
        self.frame_animator.stand_ins.get(&window_id).copied()
    }
}
