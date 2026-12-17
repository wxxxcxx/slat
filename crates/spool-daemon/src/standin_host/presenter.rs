use super::managed::ManagedStandIns;
use crate::identity_bridge::legacy_logical_to_surface;
use spool_domain::{
    LogicalWindowId, Rect, SnapshotTarget, StandIn, StandInContent, StandInControlsPresentation,
    StandInPresenter,
};

impl StandInPresenter for ManagedStandIns {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let surface = legacy_logical_to_surface(stand_in);
        self.visible_windows.insert(surface);
        let already_presented = self.presented_rects.insert(surface, rect).is_some();
        let effective_content = match content {
            StandInContent::Snapshot(Some(screenshot)) => {
                self.last_screenshots.insert(surface, screenshot.clone());
                StandInContent::Snapshot(Some(screenshot))
            }
            StandInContent::Snapshot(None) if !already_presented => {
                StandInContent::Snapshot(self.last_screenshots.get(&surface).cloned())
            }
            other => other,
        };
        if !self.control_grace.contains(surface) {
            self.presenter.present(stand_in, rect, effective_content);
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        if self.forget_presentation(stand_in) {
            self.presenter.dismiss(stand_in);
        }
    }

    fn retire(&mut self, stand_in: StandIn) {
        // Destroy path: the ADR-0024 wrong-Space rebuild and a window that
        // left management. The screenshot cache survives for the rebuild.
        self.forget_presentation(stand_in);
        self.presenter.retire(stand_in);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        let surface = legacy_logical_to_surface(stand_in);
        self.visible_windows.insert(surface);
        if self
            .snapshot_targets
            .get(&surface)
            .is_some_and(|(_, existing)| *existing == target)
            && self.active_worker_targets.contains(&surface)
        {
            return;
        }
        let generation = self.next_generation();
        self.snapshot_targets.insert(surface, (generation, target));
        self.active_worker_targets.insert(surface);
        self.snapshots.register(surface, generation, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        let surface = legacy_logical_to_surface(stand_in);
        if self.snapshot_targets.remove(&surface).is_some() {
            self.next_generation();
            if self.active_worker_targets.remove(&surface) {
                self.snapshots.unregister(surface);
            }
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        let surface = legacy_logical_to_surface(stand_in);
        if self.presented_rects.contains_key(&surface) {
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
        self.presented_rects
            .insert(legacy_logical_to_surface(stand_in), target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        // `presented_rects` deliberately keeps the flight's endpoint here: an
        // intermediate rect would send a mid-flight snapshot worker's
        // `Ready` to the present path with a rect no timeline wants, re-framing
        // the cover off its tween. The endpoint is where the timeline lands.
        self.presenter.set_stand_in_frame(stand_in, rect)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.presenter.end_stand_in_frame_timeline(stand_in);
    }
}
