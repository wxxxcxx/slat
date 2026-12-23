//! Stand-in flight takeoff, completion, degradation, and cancellation wired
//! directly to `self.presentation`'s single flight table.

use super::*;
use spool_domain::StandInPresenter;
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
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

    /// Start one stand-in's AppKit flight, or retarget the one in flight,
    /// optionally synchronizing an opacity fade `(start_alpha, end_alpha)`.
    pub(in crate::engine_host) fn start_stand_in_frame_animation_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        opacity: Option<(f64, f64)>,
        now: Instant,
    ) {
        self.standins.begin_stand_in_frame_timeline(window_id, to);
        let from = self
            .standins
            .stand_in_window_frame(window_id)
            .or_else(|| self.presentation.flight_last_written(window_id))
            .unwrap_or(from);
        if frame_write_axes(from, to).is_none() {
            self.standins.end_stand_in_frame_timeline(window_id);
            let disposition = self.presentation.notify_animation_completed(window_id);
            self.complete_stand_in_cover(window_id, disposition);
            return;
        }
        let first_takeoff = self
            .presentation
            .record_flight_takeoff(window_id, from, to, now);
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

    pub(super) fn finish_stand_in_frame_animation(&mut self, window_id: LogicalWindowId) {
        if !self.presentation.clear_flight_timeline(window_id) {
            return;
        }
        self.standins.end_stand_in_frame_timeline(window_id);
        let disposition = self.presentation.notify_animation_completed(window_id);
        self.complete_stand_in_cover(window_id, disposition);
    }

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

    pub(in crate::engine_host) fn forget_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
    ) {
        if self.presentation.clear_flight_timeline(window_id) {
            self.standins.end_stand_in_frame_timeline(window_id);
        }
    }

    pub(super) fn degrade_stand_in_frame_animation(
        &mut self,
        window_id: LogicalWindowId,
        rect: Rect,
    ) {
        if !self.presentation.clear_flight_timeline(window_id) {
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
        let disposition = self.presentation.notify_animation_completed(window_id);
        self.complete_stand_in_cover(window_id, disposition);
    }

    pub(in crate::engine_host) fn cancel_stand_in_frame_animations(&mut self, reason: &str) {
        let windows = self.presentation.active_stand_in_flights();
        if windows.is_empty() {
            return;
        }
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

    pub(in crate::engine_host) fn retain_stand_in_animations_in_visible_spaces(
        &mut self,
        visible_space_ids: &BTreeSet<SpaceId>,
    ) {
        let dropped: Vec<LogicalWindowId> = self
            .presentation
            .active_stand_in_flights()
            .into_iter()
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

    pub(in crate::engine_host) fn retain_stand_in_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        let dropped: Vec<LogicalWindowId> = self
            .presentation
            .active_stand_in_flights()
            .into_iter()
            .filter(|window_id| !keep.contains(window_id))
            .collect();
        for window_id in dropped {
            self.forget_stand_in_frame_animation(window_id);
        }
    }
}
