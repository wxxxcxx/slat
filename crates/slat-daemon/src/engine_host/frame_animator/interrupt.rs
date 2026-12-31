//! Interruption classes of the stand-in flight timeline.

use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn forget_stand_in_animation_for_surface(
        &mut self,
        window_id: WindowId,
    ) {
        if let Some(logical) = self.logical_for_surface(window_id) {
            self.forget_stand_in_frame_animation(logical);
        }
    }

    pub(in crate::engine_host) fn forget_frame_animation(&mut self, window_id: WindowId) {
        self.forget_stand_in_animation_for_surface(window_id);
    }

    /// Release every in-flight stand-in timeline without a diagnostic (shutdown).
    pub(in crate::engine_host) fn stop_all_frame_timelines(&mut self) {
        for window_id in self.presentation.active_stand_in_flights() {
            self.forget_stand_in_frame_animation(window_id);
        }
        self.presentation.abandon_all();
    }

    pub(in crate::engine_host) fn cancel_frame_animations(&mut self, reason: &str) {
        self.cancel_stand_in_frame_animations(reason);
    }

    /// A gesture takes the frames over: stop every stand-in timeline and let
    /// each flight land at its newest target.
    pub(in crate::engine_host) fn settle_frame_animations_for_gesture(&mut self, reason: &str) {
        let windows = self.presentation.animated_windows();
        if windows.is_empty() {
            return;
        }
        self.cancel_stand_in_frame_animations(reason);
        for window_id in windows {
            let disposition = self.presentation.notify_animation_completed(window_id);
            self.complete_stand_in_cover(window_id, disposition);
        }
    }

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

    pub(in crate::engine_host) fn retain_frame_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<LogicalWindowId>,
    ) {
        self.retain_stand_in_animations_for_kept_windows(keep);
    }
}
