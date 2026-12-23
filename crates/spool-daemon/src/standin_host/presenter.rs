use super::managed::ManagedStandIns;
use spool_domain::{
    LogicalWindowId, Rect, SnapshotTarget, SpaceId, StandIn, StandInContent,
    StandInControlsPresentation, StandInMode, StandInPresenter,
};

impl StandInPresenter for ManagedStandIns {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.visible_windows.insert(stand_in);
        let already_presented = self.presented_rects.insert(stand_in, rect).is_some();
        let effective_content = match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                self.last_screenshots.insert(stand_in, screenshot.clone());
                StandInContent::Snapshot(Some(screenshot))
            }
            StandInContent::Snapshot(None) if !already_presented => {
                let fresh = self
                    .surface_for(stand_in)
                    .and_then(|surface| self.snapshots.capture_immediate(surface));
                if let Some(screenshot) = fresh {
                    self.last_screenshots.insert(stand_in, screenshot.clone());
                    StandInContent::Snapshot(Some(screenshot))
                } else {
                    StandInContent::Snapshot(self.last_screenshots.get(&stand_in).cloned())
                }
            }
            other => other,
        };
        if !self.control_grace.contains(stand_in) {
            self.presenter.present(stand_in, rect, effective_content);
        }
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        if !self.presented_rects.contains_key(&stand_in) {
            return false;
        }
        self.presenter.move_to_space(stand_in, target_space)
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        if !self
            .presenter
            .present_on_space(stand_in, target_space, rect, mode, content.clone())
        {
            return false;
        }
        self.visible_windows.insert(stand_in);
        self.modes.insert(stand_in, mode);
        self.presented_rects.insert(stand_in, rect);
        if let StandInContent::Snapshot(Some(screenshot)) = content {
            self.last_screenshots.insert(stand_in, screenshot);
        }
        true
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.modes.insert(stand_in, mode);
        self.presenter.set_mode(stand_in, mode);
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        if self.presented_rects.contains_key(&stand_in) {
            self.presenter.order_in_standin(stand_in);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        if self.forget_presentation(stand_in) {
            self.presenter.dismiss(stand_in);
        }
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        if duration_ms == 0 {
            self.dismiss(stand_in);
            return;
        }
        if self.forget_presentation(stand_in) {
            self.presenter.dismiss_with_fade(stand_in, duration_ms);
        }
    }

    fn retire(&mut self, stand_in: StandIn) {
        // Destroy path: the ADR-0024 wrong-Space rebuild and a window that
        // left management. The screenshot cache survives for the rebuild; the
        // visual mode does not, so a new stand-in starts Resident.
        self.modes.remove(&stand_in);
        self.forget_presentation(stand_in);
        self.presenter.retire(stand_in);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        let Some(surface) = self.surface_for(stand_in) else {
            return;
        };
        self.visible_windows.insert(stand_in);
        if self
            .snapshot_targets
            .get(&stand_in)
            .is_some_and(|(_, existing)| *existing == target)
            && self.active_worker_targets.contains(&stand_in)
        {
            return;
        }
        let generation = self.next_generation();
        self.snapshot_targets.insert(stand_in, (generation, target));
        self.active_worker_targets.insert(stand_in);
        self.snapshots.register(surface, generation, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        if self.snapshot_targets.remove(&stand_in).is_some() {
            self.next_generation();
            if self.active_worker_targets.remove(&stand_in)
                && let Some(surface) = self.surface_for(stand_in)
            {
                self.snapshots.unregister(surface);
            }
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        let Some(surface) = self.surface_for(stand_in) else {
            return;
        };
        if self.presented_rects.contains_key(&stand_in) {
            let _ = self.writer.raise(surface);
        }
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.presenter.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presenter.present_controls(stand_in, controls);
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        self.presenter.stand_in_window_number(stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.presenter.stand_in_window_frame(stand_in)
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        self.presenter
            .begin_stand_in_frame_timeline(stand_in, target);
        // The flight's visible endpoint is now this rect. Bookkeeping that
        // presents on the cover's behalf — a snapshot worker `Ready` arriving
        // mid-flight — must use it, not the pre-flight presented rect: the
        // platform's endpoint branch would otherwise see a rect the timeline
        // does not want and re-frame the cover away from the frame the next
        // tick writes (ADR-0044 §2, 2026-12-04 Amendment; review finding 1).
        self.presented_rects.insert(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        // `presented_rects` deliberately keeps the flight's endpoint here: an
        // intermediate rect would send a mid-flight snapshot worker's
        // `Ready` to the present path with a rect no timeline wants, re-framing
        // the cover off its tween. The endpoint is where the timeline lands.
        self.presenter.set_stand_in_frame(stand_in, rect)
    }

    fn animate_stand_in_frame(
        &mut self,
        stand_in: StandIn,
        target: Rect,
        duration_ms: u64,
    ) -> bool {
        self.presenter
            .animate_stand_in_frame(stand_in, target, duration_ms)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.presenter.end_stand_in_frame_timeline(stand_in);
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        self.presenter.set_stand_in_opacity(stand_in, alpha);
    }
}
