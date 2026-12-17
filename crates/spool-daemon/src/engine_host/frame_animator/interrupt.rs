//! The interruption classes of the stand-in Frame Animation timeline.

use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Drop the stand-in timeline of one surface (compatibility entry point
    /// for the interruption paths that name the OS surface).
    pub(in crate::engine_host) fn forget_stand_in_animation_for_surface(
        &mut self,
        window_id: WindowId,
    ) {
        if let Some(logical) = self.logical_for_surface(window_id) {
            self.forget_stand_in_frame_animation(logical);
        }
    }

    /// Historical name kept for existing interruption call sites.
    pub(in crate::engine_host) fn forget_frame_animation(&mut self, window_id: WindowId) {
        self.forget_stand_in_animation_for_surface(window_id);
    }

    /// Release every in-flight stand-in timeline without a diagnostic (the
    /// shutdown path).
    pub(in crate::engine_host) fn stop_all_frame_timelines(&mut self) {
        let windows: Vec<LogicalWindowId> = self.frame_animator.stand_ins.keys().copied().collect();
        for window_id in windows {
            self.forget_stand_in_frame_animation(window_id);
        }
        self.presentation.abandon_all();
    }

    /// Stop every in-flight stand-in timeline. Presentation flights stay for
    /// the caller's own interruption path (reconcile, Space/display change,
    /// termination), which either lands them at their newest target or
    /// abandons them with the right diagnostic.
    pub(in crate::engine_host) fn cancel_frame_animations(&mut self, reason: &str) {
        self.cancel_stand_in_frame_animations(reason);
    }

    /// A gesture takes the frames over: stop every stand-in timeline and let
    /// each flight land at its newest target.
    pub(in crate::engine_host) fn settle_frame_animations_for_gesture(&mut self, reason: &str) {
        let windows: BTreeSet<LogicalWindowId> = self
            .presentation
            .animated_windows()
            .union(&self.frame_animator.stand_ins.keys().copied().collect())
            .copied()
            .collect();
        if windows.is_empty() {
            return;
        }
        self.cancel_stand_in_frame_animations(reason);
        for window_id in windows {
            if self.presentation.notify_animation_completed(window_id)
                == spool_domain::CompletionDisposition::Resident
            {
                self.standins
                    .set_mode(window_id, spool_domain::StandInMode::Resident);
            }
        }
    }

    /// Drop every timeline whose window is not on a Visible Space.
    pub(in crate::engine_host) fn cancel_frame_animations_outside_visible_spaces(&mut self) {
        match self.visible_spaces() {
            Ok(visible) => {
                let visible = visible.into_iter().map(|(space, _)| space).collect();
                self.retain_frame_animations_in_visible_spaces(&visible);
            }
            Err(_) => self.cancel_frame_animations("visible spaces unreadable"),
        }
    }

    pub(in crate::engine_host) fn retain_frame_animations_in_visible_spaces(
        &mut self,
        visible_space_ids: &BTreeSet<SpaceId>,
    ) {
        self.retain_stand_in_animations_in_visible_spaces(visible_space_ids);
    }

    /// Drop the timelines of windows that left management.
    pub(in crate::engine_host) fn retain_frame_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        self.retain_stand_in_animations_for_kept_windows(keep);
    }
}
