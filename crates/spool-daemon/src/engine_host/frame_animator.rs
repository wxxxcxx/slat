//! Frame Animation (ADR-0046): the engine's own layout-transition timeline.
//!
//! A layout pass no longer hands the interpolation to the application. It
//! decides the target frame and stamps the transition kind `Animated`; this
//! module owns the per-frame writes:
//!
//! - **Absolute-time timeline.** Every animation carries an `Instant` start
//!   and a [`FrameAnimationSpec`] (the configured duration, `ease-out-cubic`).
//!   The engine loop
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
//! A target that arrives while a window is in flight retargets the running
//! timeline: the window's current visual frame (one single-window
//! WindowServer read) becomes the new start, and the eased interpolation runs
//! from there toward the newest target (ADR-0046 §3). The window never jumps
//! back to its origin and never lands on the old target first. When the
//! visual frame is unreadable, the current segment finishes and the newest
//! target starts a new segment from its landing frame; that degradation is
//! reported once per segment.

use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};
mod advance;
mod interrupt;
mod stand_in;
mod state;
#[cfg(test)]
pub(in crate::engine_host) use state::DEGRADATION_REPEAT_REPORT_EVERY;
pub(in crate::engine_host) use state::{FrameAnimator, FrameDegradation, StandInFrameAnimation};

use super::*;
use spool_domain::LogicalWindowId;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, FRAME_ANIMATION_GUARD_MARGIN, FrameAnimationSpec,
    FrameTransition, LayoutWindowReason, Reach, SpaceId, TransitionKind, WriteIntent, WriteKind,
    frame_rate_ceiling_hz, frame_write_axes, frame_write_budget, frame_write_operations,
    landing_write_axes,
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
    /// Start one window's frame animation, or retarget the one already in
    /// flight.
    ///
    /// A second target while the window is in flight restarts the timeline
    /// from the window's current visual frame ([`Self::retarget_frame_animation`]),
    /// so the motion continues toward the newest target without a rewind or
    /// an intermediate landing. A window already at its target is written
    /// once, instantly.
    pub(in crate::engine_host) fn start_frame_animation(
        &mut self,
        window_id: WindowId,
        from: Rect,
        to: Rect,
        space_id: Option<SpaceId>,
        interactive: bool,
        now: Instant,
    ) {
        let spec = self.frame_animation_spec;
        if self.frame_animator.owns(window_id) {
            self.retarget_frame_animation(window_id, to, now);
            return;
        }
        if frame_write_axes(from, to).is_none() {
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
                fallback_reported: false,
            },
        );
        // The timeline's suppression opens with its first frame and closes on
        // every exit path (`end_frame_timeline` below); toggling the
        // application's own animation per frame would double every frame's
        // Accessibility round trips (Item #166).
        self.writer.begin_frame_timeline(window_id);
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(space_id) {
            memory.arm_animation_guard(
                legacy_surface_to_logical(window_id),
                now + spec.duration + FRAME_ANIMATION_GUARD_MARGIN,
            );
        }
    }

    /// Restart an in-flight timeline toward a newer target from the window's
    /// current visual frame (ADR-0046 §3).
    ///
    /// The single-window WindowServer read is the compositor's truth, so the
    /// new segment starts exactly where the user sees the window: no rewind to
    /// the old `from`, no intermediate landing on the old `to`. The window
    /// keeps one timeline — the newest target always wins, and repeated
    /// retargets each restart the clock instead of stacking segments.
    ///
    /// When the visual frame cannot be read, the current segment keeps its
    /// target and the newest one is queued behind it; the continuation starts
    /// from the landing frame ([`Self::complete_frame_animation`]). That
    /// degradation is reported once per segment.
    fn retarget_frame_animation(&mut self, window_id: WindowId, to: Rect, now: Instant) {
        let spec = self.frame_animation_spec;
        let Some(animation) = self.frame_animator.animations.get(&window_id).copied() else {
            return;
        };
        if frames_agree(animation.to, to) {
            return;
        }
        let Some(observed) = self.desktop.window_server_frame(window_id) else {
            let mut report = false;
            if let Some(animation) = self.frame_animator.animations.get_mut(&window_id) {
                animation.queued_target = Some(to);
                if !animation.fallback_reported {
                    animation.fallback_reported = true;
                    report = true;
                }
            }
            if report {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                fields.insert("reason".into(), "WindowServer frame unreadable".into());
                fields.insert(
                    "fallback".into(),
                    "finish the current segment, then start from its landing frame".into(),
                );
                self.desktop_diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Notice,
                    "frame animation retarget without a visual frame",
                    fields,
                    BTreeMap::new(),
                ));
            }
            return;
        };
        self.frame_animator.animations.insert(
            window_id,
            FrameAnimation {
                space_id: animation.space_id,
                from: observed,
                to,
                start: now,
                interactive: animation.interactive,
                last_written: observed,
                verify_attempts: 0,
                queued_target: None,
                fallback_reported: false,
            },
        );
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(animation.space_id) {
            memory.arm_animation_guard(
                legacy_surface_to_logical(window_id),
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
        excluded: &BTreeSet<LogicalWindowId>,
        pass_now: Instant,
    ) {
        let grace = self.control_grace();
        for result in &report.window_results {
            let window_id = result.window_id;
            match &result.status {
                LayoutWindowStatus::Written(_) => {
                    if result.transition.kind != TransitionKind::Animated
                        || excluded.contains(&window_id)
                        || grace.contains(legacy_logical_to_surface(window_id))
                    {
                        continue;
                    }
                    match result.transition.from {
                        Some(from) => self.start_frame_animation(
                            legacy_logical_to_surface(window_id),
                            from,
                            result.transition.to,
                            space_id,
                            interactive,
                            pass_now,
                        ),
                        // No readable start frame: the interpolation has no
                        // origin, so the target lands in one write instead.
                        None => {
                            let _ = self.writer.write(
                                legacy_logical_to_surface(window_id),
                                WriteIntent::place(result.transition.to, false),
                            );
                        }
                    }
                }
                LayoutWindowStatus::Rejected { .. } => {
                    self.forget_frame_animation(legacy_logical_to_surface(window_id));
                }
                // A guarded window's pass reports `AlreadyAtTarget` for its
                // in-flight frame. If that entry carries a *newer* target,
                // the timeline retargets from the current visual frame. Any
                // other skip drops the timeline: the window is gone,
                // unreadable or clamped and the existing paths own it again.
                LayoutWindowStatus::Skipped(reason) => {
                    if !self
                        .frame_animator
                        .owns(legacy_logical_to_surface(window_id))
                    {
                        continue;
                    }
                    if matches!(reason, LayoutWindowReason::AlreadyAtTarget) {
                        let newer = self
                            .frame_animator
                            .animations
                            .get(&legacy_logical_to_surface(window_id))
                            .is_some_and(|animation| {
                                !frames_agree(animation.to, result.transition.to)
                            });
                        if newer {
                            self.retarget_frame_animation(
                                legacy_logical_to_surface(window_id),
                                result.transition.to,
                                pass_now,
                            );
                        }
                    } else {
                        self.forget_frame_animation(legacy_logical_to_surface(window_id));
                    }
                }
            }
        }
    }

    /// Advance every in-flight timeline to the clock `now`.
    ///
    /// The end of one timeline: verify the landing, land it instantly when it
    /// missed, release the window's guard, and start the queued continuation.
    pub(super) fn finish_frame_animation(&mut self, window_id: WindowId, now: Instant) {
        let spec = self.frame_animation_spec;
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
                self.degrade_frame_animation(
                    window_id,
                    FrameDegradation::Clamped,
                    Some(observed),
                    animation.verify_attempts,
                    None,
                );
            }
            Some(_) => self.frame_animator.clear_degradation(window_id),
            None if animation.queued_target.is_some() => {
                // Ticket 03's fallback owns this case: the queued target
                // starts its own segment from the landing frame, and the
                // unreadable visual frame was already reported once per
                // segment when the retarget was attempted.
            }
            None => {
                // An unreadable frame is a missing fact (ADR-0032), not a
                // landing: the end check cannot verify, so the timeline is
                // degraded (landed instantly, reported once) instead of
                // silently reporting success.
                self.degrade_frame_animation(
                    window_id,
                    FrameDegradation::Unreadable,
                    None,
                    animation.verify_attempts,
                    None,
                );
            }
        }
        self.complete_frame_animation(window_id, now);
    }

    /// Stop a window's timeline and land it: the generic degradation of
    /// ADR-0046 §4.
    ///
    /// One refused write, one clamped size through the bounded repair, and one
    /// unreadable frame all end the same way — stop owning the frame, write
    /// the target once (the platform clamps it to the window's own limits, so
    /// the landing is the closest reachable frame), and report one bounded
    /// diagnostic. Nothing here retries: a degraded window hands its geometry
    /// back to the settled paths instead of spinning the timeline.
    fn degrade_frame_animation(
        &mut self,
        window_id: WindowId,
        degradation: FrameDegradation,
        observed: Option<Rect>,
        attempts: u8,
        write_error: Option<String>,
    ) {
        let Some(animation) = self.frame_animator.animations.remove(&window_id) else {
            return;
        };
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(animation.space_id) {
            memory.clear_animation_guard(legacy_surface_to_logical(window_id));
        }
        // The newest target wins: a queued continuation is landed directly
        // instead of the older segment target the degraded timeline was on.
        // The landing is written while the timeline's suppression is still
        // held, so it lands instantly, and the hold is released right after
        // (Item #166).
        let target = animation.queued_target.unwrap_or(animation.to);
        let landing = self
            .writer
            .write(window_id, WriteIntent::place(target, true));
        self.writer.end_frame_timeline(window_id);
        let Some(repeats) = self.frame_animator.note_degradation(window_id, degradation) else {
            return;
        };
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), degradation.reason().into());
        fields.insert("requested".into(), format!("{target:?}"));
        if let Some(observed) = observed {
            fields.insert("observed".into(), format!("{observed:?}"));
        }
        if attempts > 0 {
            fields.insert("attempts".into(), attempts.to_string());
        }
        if let Some(write_error) = write_error {
            fields.insert("writeError".into(), write_error);
        }
        if repeats > 0 {
            fields.insert("repeats".into(), repeats.to_string());
        }
        match landing {
            Ok(()) => {
                fields.insert("landing".into(), "written".into());
            }
            Err(error) => {
                fields.insert("landing".into(), "refused".into());
                fields.insert("landingError".into(), error.to_string());
            }
        }
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            degradation.level(),
            "frame animation degraded",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Drop the timeline, release the guard, and start a queued continuation
    /// from the landing frame.
    fn complete_frame_animation(&mut self, window_id: WindowId, now: Instant) {
        let Some(animation) = self.frame_animator.animations.remove(&window_id) else {
            return;
        };
        // The landing has been written and judged by the end check, so the
        // application may animate its own frames again.
        self.writer.end_frame_timeline(window_id);
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(animation.space_id) {
            memory.clear_animation_guard(legacy_surface_to_logical(window_id));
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

    /// Test seam: the pacing clock's current frame rate.
    #[cfg(test)]
    pub(in crate::engine_host) fn frame_animation_hz(&self) -> u32 {
        self.frame_animator.clock.hz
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
