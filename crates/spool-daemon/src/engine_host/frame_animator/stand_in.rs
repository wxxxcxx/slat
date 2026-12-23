//! The stand-in half of the Frame Animation timeline (ADR-0046 as amended by
//! Item #155).
//!
//! A Snapshot Proxy is Spool's own `NSWindow`: takeoff writes the exact
//! origin, hands one `NSAnimationContext` tween to AppKit, and the engine
//! lands the exact target at the [`FrameAnimationSpec`] deadline (ADR-0047
//! Amendment). That is what keeps the in-flight motion cheap and smooth while
//! the real window stays parked until the endpoint.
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
    /// Test convenience wrapper for starting a stand-in frame timeline with no
    /// opacity fade.
    #[cfg(test)]
    pub(in crate::engine_host) fn start_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        now: Instant,
    ) {
        self.start_stand_in_frame_animation_with_opacity(window_id, from, to, None, now);
    }

    /// Start one stand-in's frame timeline, or retarget the one in flight,
    /// optionally synchronizing an opacity fade `(start_alpha, end_alpha)`.
    ///
    /// `from` is the episode's pre-animation frame; a readable cover frame
    /// wins over it, because the platform's own window is the truth about
    /// where the cover currently sits (a retarget must not rewind the cover).
    pub(in crate::engine_host) fn start_stand_in_frame_animation_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        opacity: Option<(f64, f64)>,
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
            let disposition = self.presentation.notify_animation_completed(window_id);
            self.complete_stand_in_cover(window_id, disposition);
            return;
        }
        let first_takeoff = !self.frame_animator.stand_ins.contains_key(&window_id);
        // Insert before touching the platform so a refused takeoff placement
        // or animation hand-off still reaches `degrade_stand_in_frame_animation`
        // and reports visibly (engineering rule 5).
        self.frame_animator.stand_ins.insert(
            window_id,
            StandInFrameAnimation {
                from,
                to,
                start: now,
                last_written: from,
            },
        );
        if first_takeoff && !self.standins.set_stand_in_frame(window_id, from) {
            self.degrade_stand_in_frame_animation(window_id, to);
            return;
        }
        if first_takeoff && let Some((start_alpha, _)) = opacity {
            self.standins.set_stand_in_opacity(window_id, start_alpha);
        }
        let duration_ms = self.frame_animation_spec.duration.as_millis() as u64;
        let ok = match opacity {
            Some((_, end_alpha)) => self.standins.animate_stand_in_frame_with_opacity(
                window_id,
                to,
                duration_ms,
                Some(end_alpha),
            ),
            None => self
                .standins
                .animate_stand_in_frame(window_id, to, duration_ms),
        };
        if !ok {
            self.degrade_stand_in_frame_animation(window_id, to);
        }
    }

    /// One stand-in sits on its target and its timeline is over: hand the
    /// landing back to the presentation, which the loop boundary turns into
    /// the queued landing. No frame write happens here.
    pub(super) fn finish_stand_in_frame_animation(&mut self, window_id: LogicalWindowId) {
        if self.frame_animator.stand_ins.remove(&window_id).is_none() {
            return;
        }
        self.standins.end_stand_in_frame_timeline(window_id);
        // A finished timeline is a landing request on the single presentation
        // state machine: a `Land` endpoint is written by the loop-boundary
        // drain (which also settles deferred Maximize exit siblings after the
        // target lands); a `Resident` endpoint keeps its cover and owes its
        // siblings their restore now.
        let disposition = self.presentation.notify_animation_completed(window_id);
        self.complete_stand_in_cover(window_id, disposition);
    }

    /// Apply what a stand-in completion means for its cover and for any
    /// deferred Maximize exit siblings waiting on this window's endpoint: a
    /// `Resident` endpoint keeps the cover and owes its siblings their restore
    /// now, a `Land` endpoint's siblings wait for the landing drain, and an
    /// unknown flight still releases any siblings rather than stranding them.
    pub(super) fn complete_stand_in_cover(
        &mut self,
        window_id: LogicalWindowId,
        disposition: spool_domain::CompletionDisposition,
    ) {
        match disposition {
            spool_domain::CompletionDisposition::Resident => {
                self.standins
                    .set_mode(window_id, spool_domain::StandInMode::Resident);
            }
            spool_domain::CompletionDisposition::Dismissed => {
                self.standins.dismiss(window_id);
                self.standins.unregister_snapshot(window_id);
            }
            spool_domain::CompletionDisposition::Land
            | spool_domain::CompletionDisposition::Unknown => {}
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
        // The cover refused or vanished mid-timeline, but the flight's landing
        // still owns the real window: complete it so the landing path runs
        // instead of a flight that waits forever (engineering rule 5).
        let disposition = self.presentation.notify_animation_completed(window_id);
        self.complete_stand_in_cover(window_id, disposition);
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
