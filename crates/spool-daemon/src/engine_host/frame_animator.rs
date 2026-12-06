//! Frame Animation (ADR-0046): the engine's own layout-transition timeline.
//!
//! A layout pass no longer hands the interpolation to the application. It
//! decides the target frame and stamps the transition kind `Animated`; this
//! module owns the per-frame writes:
//!
//! - **Absolute-time timeline.** Every animation carries an `Instant` start
//!   and a [`FrameAnimationSpec`] (220 ms, `ease-out-cubic`). The engine loop
//!   passes `now` in; nothing here asks the platform for a clock.
//! - **Only the changed axes per frame.** [`frame_write_axes`] narrows each
//!   frame write to the axes that actually moved; a both-axes frame is one
//!   `Full` write, which the platform sends as `size → position → size`.
//! - **Per-frame budget.** [`frame_write_budget`] caps the platform writes one
//!   frame may spend (2 by default, 1 after an over-budget frame; a whole-frame
//!   write counts three). Windows left over wait for the next frame — no dropped
//!   frame, no stacked writes.
//! - **Adaptive rate.** [`frame_hz_after`] drops a ladder rung after a run of
//!   over-budget frames and climbs one after a run with headroom; the loop's
//!   own rate caps it. A late frame is simply the next frame — the total
//!   duration never extends.
//! - **End check.** The final frame writes the target and reads the window's
//!   WindowServer frame; a disagreement is rewritten within
//!   `spec.verify_attempts` and then reported once and stopped.
//!   A refused write lands instantly, reports once, and stops.
//! - **Interruption stops the timeline.** Every layout-write gate and every
//!   interruption class named by ADR-0046 §3 drops the animations it owns and
//!   leaves the window to the existing paths.
//!
//! A target that arrives while a window is in flight waits for the current
//! segment to finish and then starts a new one from its landing frame. That
//! is the pre-ADR-0046 "finish the segment, then go" semantics; ticket 03
//! replaces it with "retarget from the current visual frame".

mod state;
pub(in crate::engine_host) use state::FrameAnimator;

use super::*;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, FRAME_ANIMATION_GUARD_MARGIN, FrameAnimationSpec,
    FrameTransition, LayoutWindowReason, Reach, SpaceId, TransitionKind, WriteIntent, WriteKind,
    frame_write_axes, frame_write_budget, frame_write_operations, landing_write_axes,
};
use state::{FrameAnimation, frames_agree};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Start (or queue a continuation for) one window's frame animation.
    ///
    /// A second target while the window is in flight is remembered, not
    /// applied: the current segment finishes and the queued one starts from
    /// its landing frame (ticket 03 replaces this with a visual-frame
    /// retarget). A window already at its target is written once, instantly.
    pub(in crate::engine_host) fn start_frame_animation(
        &mut self,
        window_id: WindowId,
        from: Rect,
        to: Rect,
        space_id: Option<SpaceId>,
        interactive: bool,
        now: Instant,
    ) {
        let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
        if frame_write_axes(from, to).is_none() {
            return;
        }
        if let Some(animation) = self.frame_animator.animations.get_mut(&window_id) {
            if !frames_agree(animation.to, to) {
                animation.queued_target = Some(to);
            }
            return;
        }
        self.frame_animator.animations.insert(
            window_id,
            FrameAnimation {
                space_id,
                from,
                to,
                start: now,
                interactive,
                last_written: from,
                verify_attempts: 0,
                queued_target: None,
            },
        );
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(space_id) {
            memory.arm_animation_guard(
                window_id,
                now + spec.duration + FRAME_ANIMATION_GUARD_MARGIN,
            );
        }
    }

    /// Record the animations a layout pass's animated writes asked for.
    ///
    /// Called right after the pass, like `arm_tween_exemptions` used to be.
    /// A window the pass rejected or skipped with a different target drops
    /// its timeline; a drag-follow window, a control-grace window and a
    /// window with no known start frame never start one (the last case lands
    /// the target instantly instead).
    pub(in crate::engine_host) fn register_frame_animations(
        &mut self,
        report: &LayoutPassReport,
        space_id: Option<SpaceId>,
        interactive: bool,
        excluded: &BTreeSet<WindowId>,
        pass_now: Instant,
    ) {
        let grace = self.control_grace();
        for result in &report.window_results {
            let window_id = result.window_id;
            match &result.status {
                LayoutWindowStatus::Written(_) => {
                    if result.transition.kind != TransitionKind::Animated
                        || excluded.contains(&window_id)
                        || grace.contains(window_id)
                    {
                        continue;
                    }
                    match result.transition.from {
                        Some(from) => self.start_frame_animation(
                            window_id,
                            from,
                            result.transition.to,
                            space_id,
                            interactive,
                            pass_now,
                        ),
                        // No readable start frame: the interpolation has no
                        // origin, so the target lands in one write instead.
                        None => {
                            let _ = self
                                .writer
                                .write(window_id, WriteIntent::place(result.transition.to, false));
                        }
                    }
                }
                LayoutWindowStatus::Rejected { .. } => {
                    self.forget_frame_animation(window_id);
                }
                // A guarded window's pass reports `AlreadyAtTarget` for its
                // in-flight frame. If that entry carries a *newer* target, the
                // timeline queues it behind the current segment (ticket 02's
                // finish-then-start semantics). Any other skip drops the
                // timeline: the window is gone, unreadable or clamped and the
                // existing paths own it again.
                LayoutWindowStatus::Skipped(reason) => {
                    if !self.frame_animator.owns(window_id) {
                        continue;
                    }
                    if matches!(reason, LayoutWindowReason::AlreadyAtTarget) {
                        let newer = self.frame_animator.animations.get(&window_id).is_some_and(
                            |animation| !frames_agree(animation.to, result.transition.to),
                        );
                        if newer
                            && let Some(animation) =
                                self.frame_animator.animations.get_mut(&window_id)
                        {
                            animation.queued_target = Some(result.transition.to);
                        }
                    } else {
                        self.forget_frame_animation(window_id);
                    }
                }
            }
        }
    }

    /// Advance every in-flight timeline to the clock `now`.
    ///
    /// The gates at the top are the interruption classes that stop every
    /// layout write; each window's own interruptions arrive through
    /// [`Self::forget_frame_animation`] or the retain helpers below.
    pub(in crate::engine_host) fn advance_frame_animations(&mut self, now: Instant) {
        if self.frame_animator.is_empty() {
            return;
        }
        if !self.facts.effective_tiling_enabled()
            || !self.desktop_io_enabled
            || self.split_handle_drag.is_active()
            || self.slot_drag.is_some()
        {
            self.cancel_frame_animations("layout writes are gated");
            return;
        }
        let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
        if !self.frame_animator.frame_due(&spec, now) {
            return;
        }
        // The ceiling is the engine loop's own rate: the animator cannot emit
        // faster than the loop calls it, and no refresh-rate port exists yet.
        // (ADR-0046 §2 asks for the display refresh rate; that read has no
        // port in this tree — recorded as a follow-up, not silently capped.)
        let ceiling = self.spaces.config().loop_hz.max(spec.min_hz);
        let budget = frame_write_budget(
            &spec,
            self.frame_animator.clock.last_cost,
            self.frame_animator.clock.hz,
        );
        let started = Instant::now();
        let mut operations = 0usize;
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
            if operations > 0 && operations + ops > budget {
                // Deferred to the next frame: the budget staggers windows,
                // it never stacks writes on one tick.
                break;
            }
            if self.write_frame_plan(window_id, frame, axes, now) {
                operations += ops;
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
            self.report_window_error(
                "frame animation write refused",
                window_id,
                error.to_string(),
            );
            self.finish_frame_animation(window_id, now);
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

    /// The end of one timeline: verify the landing, land it instantly when it
    /// missed, release the window's guard, and start the queued continuation.
    fn finish_frame_animation(&mut self, window_id: WindowId, now: Instant) {
        let spec = FrameAnimationSpec::LAYOUT_TRANSITION;
        let Some(animation) = self.frame_animator.animations.get(&window_id).copied() else {
            return;
        };
        match self.desktop.window_server_frame(window_id) {
            Some(observed) if !frames_agree(observed, animation.to) => {
                if animation.verify_attempts < spec.verify_attempts {
                    // Bounded repair: keep the timeline alive with one more
                    // attempt; the next due frame rewrites the target whole.
                    let mut animation = animation;
                    animation.verify_attempts += 1;
                    animation.last_written = observed;
                    self.frame_animator.animations.insert(window_id, animation);
                    return;
                }
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                fields.insert("attempts".into(), animation.verify_attempts.to_string());
                fields.insert("observed".into(), format!("{:?}", observed));
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Error,
                    "frame animation end check failed",
                    fields,
                    BTreeMap::new(),
                ));
            }
            Some(_) => {}
            None => {
                // An unreadable frame is a missing fact (ADR-0032), not a
                // landing: the end check cannot verify, so it says so once and
                // stops instead of silently reporting success.
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                fields.insert("reason".into(), "WindowServer frame unreadable".into());
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "frame animation end check unverified",
                    fields,
                    BTreeMap::new(),
                ));
            }
        }
        self.complete_frame_animation(window_id, now);
    }

    /// Drop the timeline, release the guard, and start a queued continuation
    /// from the landing frame.
    fn complete_frame_animation(&mut self, window_id: WindowId, now: Instant) {
        let Some(animation) = self.frame_animator.animations.remove(&window_id) else {
            return;
        };
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(animation.space_id) {
            memory.clear_animation_guard(window_id);
        }
        if let Some(next) = animation.queued_target
            && frame_write_axes(animation.to, next).is_some()
        {
            self.start_frame_animation(
                window_id,
                animation.to,
                next,
                animation.space_id,
                animation.interactive,
                now,
            );
        }
    }

    /// Drop one window's timeline (an interruption class that owes one window).
    pub(in crate::engine_host) fn forget_frame_animation(&mut self, window_id: WindowId) {
        let Some(animation) = self.frame_animator.animations.remove(&window_id) else {
            return;
        };
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(animation.space_id) {
            memory.clear_animation_guard(window_id);
        }
    }

    /// Drop every in-flight timeline (the interruption classes that owe no
    /// window). `reason` names the class in diagnostics; each stopped window
    /// is reported once so the stop is visible rather than silent.
    pub(in crate::engine_host) fn cancel_frame_animations(&mut self, reason: &str) {
        if self.frame_animator.is_empty() {
            return;
        }
        let windows: Vec<WindowId> = self.frame_animator.animations.keys().copied().collect();
        for window_id in &windows {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), reason.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "frame animation stopped",
                fields,
                BTreeMap::new(),
            ));
        }
        for window_id in windows {
            self.forget_frame_animation(window_id);
        }
    }

    /// Drop every timeline whose window is not on a Visible Space. An
    /// unreadable display inventory cannot vouch for any Space, so every
    /// timeline is dropped.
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
        let dropped: Vec<WindowId> = self
            .frame_animator
            .animations
            .iter()
            .filter(|(_, animation)| {
                !animation
                    .space_id
                    .is_some_and(|space| visible_space_ids.contains(&space))
            })
            .map(|(window_id, _)| *window_id)
            .collect();
        for window_id in dropped {
            self.forget_frame_animation(window_id);
        }
    }

    /// Drop the timelines of windows that left management (`keep` is the set
    /// the reconcile still manages).
    pub(in crate::engine_host) fn retain_frame_animations_for_kept_windows(
        &mut self,
        keep: &BTreeSet<WindowId>,
    ) {
        let dropped: Vec<WindowId> = self
            .frame_animator
            .animations
            .keys()
            .copied()
            .filter(|window_id| !keep.contains(window_id))
            .collect();
        for window_id in dropped {
            self.forget_frame_animation(window_id);
        }
    }

    /// Test seam: the in-flight animation of one window.
    #[cfg(test)]
    pub(in crate::engine_host) fn frame_animation(
        &self,
        window_id: WindowId,
    ) -> Option<FrameAnimation> {
        self.frame_animator.animations.get(&window_id).copied()
    }
}
