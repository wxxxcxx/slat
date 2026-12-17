//! The per-frame driver of the stand-in Frame Animation timeline.

use super::state::frames_agree;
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
        let budget = frame_write_budget(
            &spec,
            self.frame_animator.clock.last_cost,
            self.frame_animator.clock.hz,
        );
        let started = Instant::now();
        let mut operations = 0usize;
        let stand_in_ids: Vec<LogicalWindowId> =
            self.frame_animator.stand_ins.keys().copied().collect();
        let count = stand_in_ids.len();
        let start = self.frame_animator.clock.cursor % count.max(1);
        let mut written = 0usize;
        for offset in 0..count {
            let window_id = stand_in_ids[(start + offset) % count];
            if operations > 0 && operations + 1 > budget {
                break;
            }
            if self.write_stand_in_frame(window_id, &spec, now) {
                operations += 1;
                written += 1;
            }
        }
        if count > 0 {
            self.frame_animator.clock.cursor = (start + written) % count;
        }
        let cost = started.elapsed();
        self.frame_animator.record_frame(&spec, now, cost, ceiling);
    }

    /// Write one stand-in frame at `now`; `true` when the platform took it.
    fn write_stand_in_frame(
        &mut self,
        window_id: LogicalWindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> bool {
        let Some(mut animation) = self.frame_animator.stand_ins.get(&window_id).copied() else {
            return false;
        };
        let elapsed = animation.elapsed(now);
        let finishing = spec.finished(elapsed);
        let frame = if finishing {
            animation.to
        } else {
            spec.frame(animation.from, animation.to, elapsed)
        };
        let moved = if finishing {
            animation.last_written != frame
        } else {
            !frames_agree(animation.last_written, frame)
        };
        if !moved {
            if finishing {
                self.finish_stand_in_frame_animation(window_id);
            }
            return false;
        }
        if !self.standins.set_stand_in_frame(window_id, frame) {
            self.degrade_stand_in_frame_animation(window_id, animation.to);
            return false;
        }
        animation.last_written = frame;
        self.frame_animator.stand_ins.insert(window_id, animation);
        if finishing {
            self.finish_stand_in_frame_animation(window_id);
        }
        true
    }
}
