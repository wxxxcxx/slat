//! The per-frame driver of the Frame Animation timeline.
//!
//! Split out of the parent module so the file stays inside the repository's
//! production length limit; it is one `EngineHost` impl: the tick entry point
//! (`advance_frame_animations`), the frame planner, the writer, and the
//! deferred end-check trigger. The timeline lifecycle (start / register /
//! finish / cancel) lives in the parent module.

use super::*;
use crate::identity_bridge::legacy_surface_to_logical;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// The gates at the top are the interruption classes that stop every
    /// layout write; each window's own interruptions arrive through
    /// [`Self::forget_frame_animation`] or the retain helpers below.
    pub(in crate::engine_host) fn advance_frame_animations(&mut self, now: Instant) {
        if self.frame_animator.is_empty() {
            return;
        }
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled {
            self.cancel_frame_animations("layout writes are gated");
            return;
        }
        if self.split_handle_drag.is_active() || self.slot_drag.is_some() {
            // A gesture owns the frames: the timelines stop, but their flights
            // land at their own targets instead of waiting for a completion
            // no stopped timeline can deliver (Item #155).
            self.settle_frame_animations_for_gesture("a gesture owns the frames");
            return;
        }
        let spec = self.frame_animation_spec;
        if !self.frame_animator.frame_due(&spec, now) {
            return;
        }
        // The frame-rate ceiling is the display's measured refresh rate (ADR-0046
        // §2), read through the window-reading port and clamped into the
        // animation range. An unreadable rate (no such display, a mode reporting
        // 0/NaN/absurd Hz) falls back to the engine loop rate — which is also the
        // dispatch cap, so it can never become the ladder's ceiling by accident.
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
        let mut stand_in_operations = 0usize;
        // The stand-in side of every seam first: it is Spool's own window,
        // written with one direct `setFrame`, and it is what the user sees
        // while the real window is behind it. It shares this tick's `now` and
        // spec with the real windows below, but each side holds its own
        // budget (Item #167): otherwise the stand-in's one write would spend
        // the real window's whole-frame write and the visible real window
        // would stand still for the entire cover flight.
        let stand_in_ids: Vec<WindowId> = self.frame_animator.stand_ins.keys().copied().collect();
        for window_id in stand_in_ids {
            if stand_in_operations > 0 && stand_in_operations + 1 > budget {
                // Same rule as the real windows: a deferred write waits for
                // the next frame instead of stacking on this one.
                break;
            }
            if self.write_stand_in_frame(window_id, &spec, now) {
                stand_in_operations += 1;
            }
        }
        // The real windows start their own count from zero for the same
        // reason: the stand-in writes above never consume their budget.
        let mut real_operations = 0usize;
        let mut windows_written = 0usize;
        let window_ids: Vec<WindowId> = self.frame_animator.animations.keys().copied().collect();
        let count = window_ids.len();
        let start = self.frame_animator.clock.cursor % count.max(1);
        for offset in 0..count {
            let window_id = window_ids[(start + offset) % count];
            let Some((frame, axes)) = self.next_frame_plan(window_id, &spec, now) else {
                // Nothing to write this frame. A finished window at its
                // target hands its landing to the end check.
                self.check_finished_frame(window_id, &spec, now);
                continue;
            };
            let ops = frame_write_operations(axes);
            if real_operations > 0 && real_operations + ops > budget {
                // Deferred to the next frame: the budget staggers windows,
                // it never stacks writes on one tick.
                break;
            }
            if self.write_frame_plan(window_id, frame, axes, now) {
                real_operations += ops;
                windows_written += 1;
            }
        }
        if count > 0 {
            self.frame_animator.clock.cursor = (start + windows_written) % count;
        }
        let cost = started.elapsed();
        self.frame_animator.record_frame(&spec, now, cost, ceiling);
    }

    /// The frame and axes one window owes at `now`, `None` when it owes no
    /// write this frame (nothing moved, or the window already sits exactly on
    /// its target).
    fn next_frame_plan(
        &self,
        window_id: WindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> Option<(Rect, WriteAxes)> {
        let animation = self.frame_animator.animations.get(&window_id)?;
        let elapsed = animation.elapsed(now);
        let finishing = spec.finished(elapsed);
        let frame = if finishing {
            animation.to
        } else {
            spec.frame(animation.from, animation.to, elapsed)
        };
        // A mid-flight frame writes the axes that moved; the landing frame
        // writes the exact target (strict comparison, not the mid-flight
        // tolerance), so the user sees the target to the pixel.
        let axes = if finishing {
            landing_write_axes(animation.last_written, animation.to)
        } else {
            frame_write_axes(animation.last_written, frame)
        };
        axes.map(|axes| (frame, axes))
    }

    /// Write one stand-in frame at `now`; `true` when the platform took it.
    ///
    /// A stand-in is our own `NSWindow`: one direct frame write, no axis
    /// narrowing and no end-check readback. The frame it lands on is the
    /// exact target the real window lands on, so the seam ends together.
    fn write_stand_in_frame(
        &mut self,
        window_id: WindowId,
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
        // The end frame is written to the exact target, the way the real
        // window's landing write is: a stand-in is our own `NSWindow`, so an
        // eased frame that merely sits within the layout tolerance of the
        // target is still a visible shortfall, and skipping it would end the
        // seam one epsilon off the window it covers (ADR-0046's end check
        // writes the exact target for the same reason).
        let moved = if finishing {
            animation.last_written != frame
        } else {
            !frames_agree(animation.last_written, frame)
        };
        if !moved {
            // Nothing to write this frame. A finished timeline is over
            // regardless, so its landing is not delayed by a still frame.
            if finishing {
                self.finish_stand_in_frame_animation(window_id);
            }
            return false;
        }
        if !self
            .standins
            .set_stand_in_frame(legacy_surface_to_logical(window_id), frame)
        {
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

    /// Issue one planned frame write; `true` when it was accepted. It never
    /// runs the end check itself: the target write gets one frame for the
    /// compositor to settle before the readback judges it.
    fn write_frame_plan(
        &mut self,
        window_id: WindowId,
        frame: Rect,
        axes: WriteAxes,
        now: Instant,
    ) -> bool {
        let Some(mut animation) = self.frame_animator.animations.get(&window_id).copied() else {
            return false;
        };
        if let Err(error) = self.writer.write(
            window_id,
            WriteIntent {
                frame,
                kind: WriteKind::Place {
                    transition: TransitionKind::Animated,
                    reach: Reach::Visible,
                    clamping: false,
                    pid: None,
                    interactive: animation.interactive,
                    axes,
                },
            },
        ) {
            // The window refuses the frame: stop owning it, land the target
            // once and report one bounded line (ADR-0046 §4). No retry — the
            // settled paths own a refusing window from here on.
            self.degrade_frame_animation(
                window_id,
                FrameDegradation::WriteRefused,
                None,
                0,
                Some(error.to_string()),
            );
            return false;
        }
        self.echo_ledger.arm_pass_writes(
            now,
            &[(
                window_id,
                FrameTransition {
                    from: Some(animation.last_written),
                    to: frame,
                    kind: TransitionKind::Animated,
                },
            )],
        );
        animation.last_written = frame;
        self.frame_animator.animations.insert(window_id, animation);
        true
    }

    /// A finished timeline that owed no write this frame: run its end check.
    fn check_finished_frame(
        &mut self,
        window_id: WindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) {
        let Some(animation) = self.frame_animator.animations.get(&window_id) else {
            return;
        };
        if spec.finished(animation.elapsed(now)) {
            self.finish_frame_animation(window_id, now);
        }
    }
}
