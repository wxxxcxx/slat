use super::super::containment::{ORIGIN_TOLERANCE, WindowTileState, rectangles_within_tolerance};
use super::super::effect::LayoutEffect;
use crate::{LogicalWindowId, Rect, SnapshotTarget, WindowLimits};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::layout) struct LayoutWindowFacts {
    pub(in crate::layout) limits: WindowLimits,
    pub(in crate::layout) live_frame: Option<Rect>,
}

/// Consecutive settled passes that may answer the same clamp with the same
/// write before the engine stops. The first pass writes the target, so this
/// allows three corrective rewrites; after that the application has answered
/// the identical target with the identical frame four times.
pub(in crate::layout) const CLAMPED_RETRY_LIMIT: usize = 4;

/// One window's stalled write episode. The pair `(effect, observed)` is the
/// progress signal: when either changes, the episode starts over; when both
/// repeat, the engine is rewriting a target the application will not accept.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutMismatch {
    effect: LayoutEffect,
    observed: Option<Rect>,
    streak: usize,
    /// The terminal diagnostic was already reported for this episode, so later
    /// passes stay silent until the episode ends.
    reported_clamp: bool,
}

/// Whether a pass made no progress on a stalled write.
///
/// The comparison mirrors [`in_place`], which is what decides that a window is
/// done: a parked window is written for its origin only, because its size
/// belongs to the capture worker, so churn there is not progress on the write
/// the engine is repeating. Visible windows compare the whole frame within the
/// layout tolerances, so sub-pixel jitter from the application is not progress
/// either — otherwise a window the application keeps answering with "about the
/// same frame" would retry forever.
fn observation_unchanged(
    effect: LayoutEffect,
    previous: Option<Rect>,
    current: Option<Rect>,
) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) if effect.parks_real_window() => {
            (previous.origin.x - current.origin.x).abs() <= ORIGIN_TOLERANCE
                && (previous.origin.y - current.origin.y).abs() <= ORIGIN_TOLERANCE
        }
        (Some(previous), Some(current)) => rectangles_within_tolerance(previous, current),
        // A missing readback is not "nothing changed" (ADR-0032): the engine
        // keeps retrying while it cannot see the result.
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::layout) enum MismatchProgress {
    /// The target or the readback moved, or the readback is unavailable: write
    /// again and report the retry.
    Retry { streak: usize },
    /// The same target and readback repeated `CLAMPED_RETRY_LIMIT` times.
    Clamped { streak: usize, first: bool },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutMemory {
    pub(in crate::layout) last_applied: HashMap<LogicalWindowId, LayoutEffect>,
    window_facts: HashMap<LogicalWindowId, LayoutWindowFacts>,
    mismatches: HashMap<LogicalWindowId, LayoutMismatch>,
    /// Windows whose last applied effect the WindowServer has confirmed, with
    /// the effect it confirmed: a confirmation covers only the write it
    /// followed, so it is keyed by effect and reset by every write.
    compositor_confirmed: HashMap<LogicalWindowId, LayoutEffect>,
    /// Deadlines until which the Frame Animation owns a window (ADR-0046
    /// §3, replacing ADR-0044's "tween exemption"): while the engine is
    /// interpolating a window's frame, no other pass may rewrite it and the
    /// compositor cross-check waits, because every intermediate frame would
    /// read as a mismatch. The daemon clears the entry when the timeline
    /// ends; the deadline is the backstop for a timeline that was orphaned.
    animation_guards: BTreeMap<LogicalWindowId, Instant>,
    /// A real-window placement that followed a resident Snapshot Proxy and is
    /// waiting for a readback to confirm the application let it land. The
    /// remembered `last_applied` stays the proxy until then, so the stand-in
    /// is never withdrawn before the real window actually occupies the slot.
    pending_landings: HashMap<LogicalWindowId, LayoutEffect>,
}

impl LayoutMemory {
    pub fn clear(&mut self) {
        self.last_applied.clear();
        self.window_facts.clear();
        self.mismatches.clear();
        self.compositor_confirmed.clear();
        self.animation_guards.clear();
        self.pending_landings.clear();
    }

    pub fn forget(&mut self, window_id: LogicalWindowId) {
        self.last_applied.remove(&window_id);
        self.window_facts.remove(&window_id);
        self.mismatches.remove(&window_id);
        self.compositor_confirmed.remove(&window_id);
        self.animation_guards.remove(&window_id);
        self.pending_landings.remove(&window_id);
    }

    /// Windows whose last applied effect parked the real window offscreen.
    /// Rescue uses this projection instead of introducing a second parked-state
    /// record.
    pub fn parked_window_ids(&self) -> Vec<LogicalWindowId> {
        self.last_applied
            .iter()
            .filter_map(|(window_id, effect)| effect.parks_real_window().then_some(*window_id))
            .collect()
    }

    pub fn parks_real_window(&self, window_id: LogicalWindowId) -> bool {
        self.last_applied
            .get(&window_id)
            .is_some_and(|effect| effect.parks_real_window())
    }

    /// The remembered offscreen frame for a window parked by Maximize or an
    /// oversized proxy. Returns `None` for a window whose real frame is visible.
    pub fn parked_frame(&self, window_id: LogicalWindowId) -> Option<Rect> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::ParkedRealWindow { offscreen_rect } => Some(*offscreen_rect),
            LayoutEffect::SnapshotProxy { offscreen_rect, .. } => Some(*offscreen_rect),
            LayoutEffect::PlaceRealWindow(_) => None,
        }
    }

    /// Every window this engine parked, with the offscreen frame it parked at.
    /// The hot-plug rescue reads this projection instead of a second parked
    /// record (Spec §5.2 step 1).
    pub fn parked_frames(&self) -> Vec<(LogicalWindowId, Rect)> {
        let mut frames = self
            .last_applied
            .iter()
            .filter_map(|(window_id, effect)| match effect {
                LayoutEffect::ParkedRealWindow { offscreen_rect }
                | LayoutEffect::SnapshotProxy { offscreen_rect, .. } => {
                    Some((*window_id, *offscreen_rect))
                }
                LayoutEffect::PlaceRealWindow(_) => None,
            })
            .collect::<Vec<_>>();
        frames.sort_by_key(|(window_id, _)| *window_id);
        frames
    }

    /// Rewrite the remembered offscreen frame of a window this engine parked.
    ///
    /// Only the offscreen edge moves: the effect keeps its variant and, for a
    /// Snapshot Proxy, the target it projects. Returns `false` when the window
    /// is not parked, so a caller cannot turn a visible window into a parked
    /// one through this seam.
    pub fn reanchor_parked_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool {
        let Some(effect) = self.last_applied.get_mut(&window_id) else {
            return false;
        };
        match effect {
            LayoutEffect::ParkedRealWindow { offscreen_rect } => {
                *offscreen_rect = frame;
                true
            }
            LayoutEffect::SnapshotProxy { offscreen_rect, .. } => {
                *offscreen_rect = frame;
                true
            }
            LayoutEffect::PlaceRealWindow(_) => false,
        }
    }

    pub fn interaction_rect(&self, window_id: LogicalWindowId) -> Option<Rect> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::PlaceRealWindow(frame) => Some(*frame),
            LayoutEffect::SnapshotProxy { proxy_rect, .. } => Some(*proxy_rect),
            LayoutEffect::ParkedRealWindow { .. } => None,
        }
    }

    /// Whether the window currently has a stand-in covering it.
    pub fn has_standin_proxy(&self, window_id: LogicalWindowId) -> bool {
        matches!(
            self.last_applied.get(&window_id),
            Some(LayoutEffect::SnapshotProxy { .. })
        )
    }

    /// The snapshot target the window's remembered layout projection implies.
    ///
    /// This is the same projection `prepare_effect` registers during a layout
    /// pass, so a stand-in rebuilt outside that pass must read its target here
    /// instead of reusing whatever was registered when the stand-in was
    /// dismissed. `None` means the remembered state is not a proxy any more.
    pub fn projected_snapshot_target(&self, window_id: LogicalWindowId) -> Option<SnapshotTarget> {
        self.last_applied.get(&window_id)?.snapshot_target()
    }

    /// The last projected window state, used by Maximize to restore a
    /// floating target's original Normal or proxy presentation on exit.
    pub fn state_for_window(&self, window_id: LogicalWindowId) -> Option<WindowTileState> {
        match self.last_applied.get(&window_id)? {
            LayoutEffect::PlaceRealWindow(frame) => Some(WindowTileState::Normal { frame: *frame }),
            effect @ LayoutEffect::SnapshotProxy { .. } => Some(effect.to_state()),
            LayoutEffect::ParkedRealWindow { .. } => None,
        }
    }

    /// Whether the WindowServer still owes `effect`'s last write one landing
    /// read. A write resets the check and one readable answer settles it, so
    /// the compositor cross-check costs one read per written window — not one
    /// per settled pass for every window that has long converged.
    ///
    /// A window the Frame Animation owns (ADR-0046 §3) is not due: the
    /// engine is still interpolating the frame toward the written target, so
    /// judging the compositor's intermediate frame would misread the
    /// in-flight frame as a mismatch and rewrite mid-flight. The check
    /// resumes when the animation clears its guard, then converges through
    /// the existing bounded retry.
    pub(in crate::layout) fn compositor_check_due(
        &self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        now: Instant,
    ) -> bool {
        if self.animation_guard_active(window_id, now) {
            return false;
        }
        self.compositor_confirmed.get(&window_id) != Some(&effect)
    }

    /// Give a window to the Frame Animation (ADR-0046 §3): until `until`, no
    /// layout pass may rewrite it and its compositor cross-check waits. The
    /// daemon arms it when the timeline starts and clears it when the
    /// timeline ends; the deadline only bounds an orphaned timeline. A fresh
    /// write supersedes the previous guard: [`Self::record_applied`] clears
    /// it first.
    pub fn arm_animation_guard(&mut self, window_id: LogicalWindowId, until: Instant) {
        self.animation_guards.insert(window_id, until);
    }

    /// Whether the Frame Animation owns `window_id` at `now`: the settled
    /// pass leaves the window alone instead of judging its in-flight frame.
    pub fn animation_guard_active(&self, window_id: LogicalWindowId, now: Instant) -> bool {
        self.animation_guards
            .get(&window_id)
            .is_some_and(|until| now < *until)
    }

    /// The deadline of `window_id`'s animation guard, when one is armed.
    pub fn animation_guard_until(&self, window_id: LogicalWindowId) -> Option<Instant> {
        self.animation_guards.get(&window_id).copied()
    }

    /// Release the window back to the layout passes once its timeline ended.
    pub fn clear_animation_guard(&mut self, window_id: LogicalWindowId) {
        self.animation_guards.remove(&window_id);
    }

    /// Take every animation guard whose deadline has passed (`until <= now`),
    /// in `LogicalWindowId` order. This is the backstop for a timeline that ended
    /// without clearing its guard: the Tween Settle Check then judges the
    /// settled frame on the next pass. The caller marks that pass dirty and
    /// nothing else happens while the list is empty, so an idle engine pays
    /// one `BTreeMap` scan per tick.
    pub fn expired_animation_guards(&mut self, now: Instant) -> Vec<LogicalWindowId> {
        let expired: Vec<LogicalWindowId> = self
            .animation_guards
            .iter()
            .filter(|(_, until)| **until <= now)
            .map(|(window_id, _)| *window_id)
            .collect();
        for window_id in &expired {
            self.animation_guards.remove(window_id);
        }
        expired
    }

    /// The effect last applied to (or found presented by) `window_id`: the
    /// target a settle check judges the compositor frame against.
    pub fn applied_effect(&self, window_id: LogicalWindowId) -> Option<LayoutEffect> {
        self.last_applied.get(&window_id).copied()
    }

    /// Record that the WindowServer's frame agreed with `effect`'s write: the
    /// settled pass stops cross-checking this window until it writes again.
    pub(in crate::layout) fn confirm_compositor(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
    ) {
        self.compositor_confirmed.insert(window_id, effect);
    }

    /// Record the effect a window was found already presenting. Unlike
    /// [`Self::record_applied`] no write happened here, so the compositor
    /// confirmation this pass may just have read stays valid.
    pub(in crate::layout) fn reaffirm_applied(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
    ) {
        self.last_applied.insert(window_id, effect);
        self.pending_landings.remove(&window_id);
    }

    /// Remember a real-window placement that followed a resident Snapshot
    /// Proxy while its readback confirmation is still missing. The remembered
    /// `last_applied` deliberately stays the proxy until the frame matches.
    /// Returns whether this is a new pending target (for bounded diagnostics).
    pub(in crate::layout) fn record_landing_attempt(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
    ) -> bool {
        self.pending_landings.insert(window_id, effect) != Some(effect)
    }

    pub(in crate::layout) fn pending_landing(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<LayoutEffect> {
        self.pending_landings.get(&window_id).copied()
    }

    pub(in crate::layout) fn clear_landing_attempt(&mut self, window_id: LogicalWindowId) {
        self.pending_landings.remove(&window_id);
    }

    /// Record that a gesture-owned settlement left `window_id` as a resident
    /// Snapshot Proxy at `proxy_rect` (Split Handle drag release). Clears the
    /// same confirmations as a layout-pass landing so reconcile converges on
    /// the new proxy rect instead of pulling the cover back.
    pub fn record_resident_proxy(
        &mut self,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: crate::Size,
    ) {
        self.record_applied(
            window_id,
            LayoutEffect::SnapshotProxy {
                proxy_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            },
        );
    }

    pub fn record_applied(&mut self, window_id: LogicalWindowId, effect: LayoutEffect) {
        self.last_applied.insert(window_id, effect);
        // A landed write invalidates the confirmation the compositor gave the
        // previous one: the next settled pass asks it once whether the new
        // frame really landed. It also supersedes the previous write's tween
        // exemption (ticket 02): the daemon re-arms one for an animation-
        // intent write after the pass; an instant write leaves none.
        self.compositor_confirmed.remove(&window_id);
        self.animation_guards.remove(&window_id);
        self.pending_landings.remove(&window_id);
    }

    pub(in crate::layout) fn record_window_facts(
        &mut self,
        window_id: LogicalWindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
    ) {
        self.window_facts
            .insert(window_id, LayoutWindowFacts { limits, live_frame });
    }

    pub(in crate::layout) fn window_facts(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<LayoutWindowFacts> {
        self.window_facts.get(&window_id).copied()
    }

    pub fn remembered_live_frame(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.window_facts
            .get(&window_id)
            .and_then(|facts| facts.live_frame)
    }

    /// The size constraints last read for a window. Maximize exit uses them to
    /// decide whether a restored frame fits before writing it, instead of
    /// placing the window and then discovering it has to be parked again.
    pub fn known_limits(&self, window_id: LogicalWindowId) -> Option<WindowLimits> {
        self.window_facts.get(&window_id).map(|facts| facts.limits)
    }

    pub fn record_live_frame(&mut self, window_id: LogicalWindowId, frame: Rect) {
        if let Some(facts) = self.window_facts.get_mut(&window_id) {
            facts.live_frame = Some(frame);
        }
    }

    /// Record one pass that read a frame different from the target it already
    /// wrote. The episode is identified by `(effect, observed)`: a new target
    /// or a new readback is progress and resets the streak.
    ///
    /// A missing readback never reaches [`MismatchProgress::Clamped`]. A failed
    /// read is a missing fact, not proof that the application refused the
    /// write (ADR-0032), so the engine keeps rewriting while it cannot see the
    /// result.
    pub(in crate::layout) fn record_mismatch(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        observed: Option<Rect>,
    ) -> MismatchProgress {
        let entry = self.mismatches.entry(window_id).or_insert(LayoutMismatch {
            effect,
            observed,
            streak: 0,
            reported_clamp: false,
        });
        let unchanged =
            entry.effect == effect && observation_unchanged(effect, entry.observed, observed);
        if unchanged {
            // Saturated at the bound: the streak is a diagnostic for "how many
            // identical answers", and letting it climb past the limit is what
            // produced the 54 seen on the real machine while nothing changed.
            entry.streak = (entry.streak + 1).min(CLAMPED_RETRY_LIMIT);
        } else {
            entry.effect = effect;
            entry.observed = observed;
            entry.streak = 1;
            entry.reported_clamp = false;
        }
        let streak = entry.streak;
        if observed.is_none() || streak < CLAMPED_RETRY_LIMIT {
            return MismatchProgress::Retry { streak };
        }
        let first = !entry.reported_clamp;
        entry.reported_clamp = true;
        MismatchProgress::Clamped { streak, first }
    }

    pub(in crate::layout) fn clear_mismatch(&mut self, window_id: LogicalWindowId) {
        self.mismatches.remove(&window_id);
    }

    /// Drop every stalled-write episode so the next pass reads each live frame
    /// again. Manual Reconcile calls this: a user asking for a fresh pass must
    /// be able to recover a window the application clamped without waiting for
    /// its target to change (ADR-0006 revision 8, restoring revision 4's
    /// escape hatch for the bounded retry).
    pub fn rearm_clamped_windows(&mut self) {
        self.mismatches.clear();
    }
}

pub(in crate::layout) fn in_place(effect: LayoutEffect, live_frame: Option<Rect>) -> bool {
    let Some(live) = live_frame else {
        return false;
    };
    let expected = effect.frame();
    if effect.parks_real_window() {
        return (live.origin.x - expected.origin.x).abs() <= ORIGIN_TOLERANCE
            && (live.origin.y - expected.origin.y).abs() <= ORIGIN_TOLERANCE;
    }
    rectangles_within_tolerance(expected, live)
}
