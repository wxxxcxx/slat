//! `StandInPresenter` seam implementation for `StandInHost` so `spool-domain`
//! layout passes drive stand-ins with zero changes to domain ports.

use super::host::StandInHost;
use spool_domain::{
    LogicalWindowId, Rect, SnapshotTarget, SpaceId, StandIn, StandInContent,
    StandInControlsPresentation, StandInMode, StandInPresenter,
};

impl StandInPresenter for StandInHost {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.snapshots.mark_visible(stand_in);
        let already_presented = self.presented_rects.insert(stand_in, rect).is_some();
        let effective_content =
            self.snapshots
                .resolve_present_content(stand_in, already_presented, content);
        if !self.parking_leases.suppresses_present(stand_in) {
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
        self.snapshots.mark_visible(stand_in);
        self.presented_rects.insert(stand_in, rect);
        if let StandInContent::Snapshot(Some(screenshot)) = content {
            self.snapshots.cache_screenshot(stand_in, screenshot);
        }
        true
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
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
        self.forget_presentation(stand_in);
        self.presenter.retire(stand_in);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        let Some(surface) = self.surface_for(stand_in) else {
            return;
        };
        self.snapshots.register(stand_in, surface, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        let surface = self.surface_for(stand_in);
        self.snapshots.unregister(stand_in, surface);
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
        self.presented_rects.insert(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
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

    fn animate_stand_in_frame_with_opacity(
        &mut self,
        stand_in: StandIn,
        target: Rect,
        duration_ms: u64,
        target_alpha: Option<f64>,
    ) -> bool {
        self.presenter.animate_stand_in_frame_with_opacity(
            stand_in,
            target,
            duration_ms,
            target_alpha,
        )
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.presenter.end_stand_in_frame_timeline(stand_in);
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        self.presenter.set_stand_in_opacity(stand_in, alpha);
    }
}
