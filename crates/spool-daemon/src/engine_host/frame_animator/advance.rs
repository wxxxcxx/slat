//! The per-frame driver of the stand-in Frame Animation timeline.

use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn advance_frame_animations(&mut self, now: Instant) {
        if self.frame_animator.is_empty() {
            return;
        }
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            self.cancel_frame_animations("layout writes are gated");
            return;
        }
        if self.slot_drag.is_some()
            || (self.split_handle_drag.is_active() && self.split_handle_follow.is_none())
        {
            self.settle_frame_animations_for_gesture("a gesture owns the frames");
            return;
        }
        let spec = self.frame_animation_spec;
        if !self.frame_animator.frame_due(&spec, now) {
            return;
        }
        let display = self.target_display();
        let refresh_rate_hz = display
            .as_ref()
            .and_then(|display| self.desktop.display_refresh_rate_hz(&display.id));
        let ceiling = frame_rate_ceiling_hz(refresh_rate_hz, self.spaces.config().loop_hz)
            .clamp(spec.min_hz, spec.max_hz);
        let started = Instant::now();
        let stand_in_ids: Vec<LogicalWindowId> =
            self.frame_animator.stand_ins.keys().copied().collect();
        for window_id in stand_in_ids {
            self.land_stand_in_frame(window_id, &spec, now);
        }
        let cost = started.elapsed();
        self.frame_animator.record_frame(&spec, now, cost, ceiling);
    }

    /// Land one stand-in on its exact target once `now` reaches the deadline.
    fn land_stand_in_frame(
        &mut self,
        window_id: LogicalWindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) {
        let Some(mut animation) = self.frame_animator.stand_ins.get(&window_id).copied() else {
            return;
        };
        let elapsed = animation.elapsed(now);
        if !spec.finished(elapsed) {
            // AppKit owns the in-flight geometry; the engine only waits for
            // the deadline and never writes per-frame `setFrame`.
            return;
        }
        if !self.standins.set_stand_in_frame(window_id, animation.to) {
            self.degrade_stand_in_frame_animation(window_id, animation.to);
            return;
        }
        animation.last_written = animation.to;
        self.frame_animator.stand_ins.insert(window_id, animation);
        self.finish_stand_in_frame_animation(window_id);
    }
}
