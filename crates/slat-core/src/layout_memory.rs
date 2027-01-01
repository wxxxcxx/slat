//! Pure per-window layout memory: the last applied layout record, remembered
//! window facts, bounded mismatch retry, compositor confirmations, and pending
//! landings. Presentation semantics live in the record type `E`, never here.

use crate::placement::{ORIGIN_TOLERANCE, rectangles_within_tolerance};
use crate::{LogicalWindowId, Rect};
use std::collections::HashMap;

/// The neutral per-window layout record the memory stores. Only geometry and
/// visibility semantics cross this trait; each outer crate supplies its own
/// record type.
pub trait LayoutRecord: Copy + PartialEq {
    /// The frame the record writes the real window to.
    fn frame(self) -> Rect;
    /// The visible frame a presentation shows for this record, if any.
    fn visible_rect(self) -> Option<Rect>;
    /// Whether the record keeps the real window hidden offscreen.
    fn hides_real_window(self) -> bool;
    /// Rewrite the offscreen frame of a hidden record. Returns `None` for a
    /// visible record so a caller cannot turn one into a hidden record through
    /// this seam.
    fn reanchor_offscreen(self, frame: Rect) -> Option<Self>;
}

impl LayoutRecord for Rect {
    fn frame(self) -> Rect {
        self
    }

    fn visible_rect(self) -> Option<Rect> {
        Some(self)
    }

    fn hides_real_window(self) -> bool {
        false
    }

    fn reanchor_offscreen(self, _frame: Rect) -> Option<Self> {
        None
    }
}

/// Consecutive settled passes that may answer the same clamp with the same
/// write before the engine stops. The first pass writes the target, so this
/// allows three corrective rewrites; after that the application has answered
/// the identical target with the identical frame four times.
pub const CLAMPED_RETRY_LIMIT: usize = 4;

/// The remembered facts for one window, keyed by the outer crate's limits
/// payload `F` and the last observed live frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutWindowFacts<F> {
    pub limits: F,
    pub live_frame: Option<Rect>,
}

/// One window's stalled write episode. The pair `(effect, observed)` is the
/// progress signal: when either changes, the episode starts over; when both
/// repeat, the engine is rewriting a target the application will not accept.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutMismatch<E> {
    effect: E,
    observed: Option<Rect>,
    streak: usize,
    /// The terminal diagnostic was already reported for this episode, so later
    /// passes stay silent until the episode ends.
    reported_clamp: bool,
}

/// Whether a pass made no progress on a stalled write.
///
/// The comparison mirrors [`layout_in_place`], which is what decides that a
/// window is done: a hidden real window is written for its origin only, because
/// its size belongs to the capture worker, so churn there is not progress on
/// the write the engine is repeating. Visible windows compare the whole frame
/// within the layout tolerances, so sub-pixel jitter from the application is
/// not progress either — otherwise a window the application keeps answering
/// with "about the same frame" would retry forever.
fn observation_unchanged<E: LayoutRecord>(
    effect: E,
    previous: Option<Rect>,
    current: Option<Rect>,
) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) if effect.hides_real_window() => {
            (previous.origin.x - current.origin.x).abs() <= ORIGIN_TOLERANCE
                && (previous.origin.y - current.origin.y).abs() <= ORIGIN_TOLERANCE
        }
        (Some(previous), Some(current)) => rectangles_within_tolerance(previous, current),
        // A missing readback is not "nothing changed" (ADR-0032): the engine
        // keeps retrying while it cannot see the result.
        _ => false,
    }
}

/// What one pass should do after a stalled write episode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MismatchProgress {
    /// The target or the readback moved, or the readback is unavailable: write
    /// again and report the retry.
    Retry { streak: usize },
    /// The same target and readback repeated [`CLAMPED_RETRY_LIMIT`] times.
    Clamped { streak: usize, first: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutMemory<E: LayoutRecord = Rect, F = ()> {
    last_applied: HashMap<LogicalWindowId, E>,
    window_facts: HashMap<LogicalWindowId, LayoutWindowFacts<F>>,
    mismatches: HashMap<LogicalWindowId, LayoutMismatch<E>>,
    /// Windows whose last applied record the WindowServer has confirmed, with
    /// the record it confirmed: a confirmation covers only the write it
    /// followed, so it is keyed by record and reset by every write.
    compositor_confirmed: HashMap<LogicalWindowId, E>,
    /// A placement that followed a resident cover and is waiting for a
    /// readback to confirm the application let it land. The remembered record
    /// stays the cover until then.
    pending_landings: HashMap<LogicalWindowId, E>,
}

impl<E: LayoutRecord, F> Default for LayoutMemory<E, F> {
    fn default() -> Self {
        Self {
            last_applied: HashMap::new(),
            window_facts: HashMap::new(),
            mismatches: HashMap::new(),
            compositor_confirmed: HashMap::new(),
            pending_landings: HashMap::new(),
        }
    }
}

impl<E: LayoutRecord, F> LayoutMemory<E, F> {
    pub fn clear(&mut self) {
        self.last_applied.clear();
        self.window_facts.clear();
        self.mismatches.clear();
        self.compositor_confirmed.clear();
        self.pending_landings.clear();
    }

    pub fn forget(&mut self, window_id: LogicalWindowId) {
        self.last_applied.remove(&window_id);
        self.window_facts.remove(&window_id);
        self.mismatches.remove(&window_id);
        self.compositor_confirmed.remove(&window_id);
        self.pending_landings.remove(&window_id);
    }

    /// Windows whose last applied record hides the real window offscreen.
    pub fn hidden_window_ids(&self) -> Vec<LogicalWindowId> {
        self.last_applied
            .iter()
            .filter_map(|(window_id, effect)| effect.hides_real_window().then_some(*window_id))
            .collect()
    }

    pub fn hides_real_window(&self, window_id: LogicalWindowId) -> bool {
        self.last_applied
            .get(&window_id)
            .is_some_and(|effect| effect.hides_real_window())
    }

    /// The remembered offscreen frame for a window whose real frame is hidden.
    /// Returns `None` for a window whose real frame is visible.
    pub fn hidden_frame(&self, window_id: LogicalWindowId) -> Option<Rect> {
        let effect = self.last_applied.get(&window_id)?;
        effect.hides_real_window().then(|| effect.frame())
    }

    /// Every window this memory hides offscreen, with the frame it is hidden
    /// at, ordered by window id.
    pub fn hidden_frames(&self) -> Vec<(LogicalWindowId, Rect)> {
        let mut frames = self
            .last_applied
            .iter()
            .filter_map(|(window_id, effect)| {
                effect
                    .hides_real_window()
                    .then_some((*window_id, effect.frame()))
            })
            .collect::<Vec<_>>();
        frames.sort_by_key(|(window_id, _)| *window_id);
        frames
    }

    /// Rewrite the remembered offscreen frame of a hidden window. Returns
    /// `false` when the window is not hidden, so a caller cannot turn a
    /// visible window into a hidden one through this seam.
    pub fn reanchor_hidden_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool {
        let Some(effect) = self.last_applied.get_mut(&window_id) else {
            return false;
        };
        let Some(updated) = (*effect).reanchor_offscreen(frame) else {
            return false;
        };
        *effect = updated;
        true
    }

    /// The visible rect the remembered record projects, if any.
    pub fn visible_rect(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.last_applied.get(&window_id)?.visible_rect()
    }

    /// The record last applied to (or found presented by) `window_id`.
    pub fn applied(&self, window_id: LogicalWindowId) -> Option<E> {
        self.last_applied.get(&window_id).copied()
    }

    /// Whether the WindowServer still owes `effect`'s last write one landing
    /// read. A write resets the check and one readable answer settles it, so
    /// the compositor cross-check costs one read per written window — not one
    /// per settled pass for every window that has long converged.
    pub fn compositor_check_due(&self, window_id: LogicalWindowId, effect: E) -> bool {
        self.compositor_confirmed.get(&window_id) != Some(&effect)
    }

    /// Record that the WindowServer's frame agreed with `effect`'s write: the
    /// settled pass stops cross-checking this window until it writes again.
    pub fn confirm_compositor(&mut self, window_id: LogicalWindowId, effect: E) {
        self.compositor_confirmed.insert(window_id, effect);
    }

    /// Record the record a window was found already presenting. Unlike
    /// [`Self::record_applied`] no write happened here, so the compositor
    /// confirmation this pass may just have read stays valid.
    pub fn reaffirm_applied(&mut self, window_id: LogicalWindowId, effect: E) {
        self.last_applied.insert(window_id, effect);
        self.pending_landings.remove(&window_id);
    }

    /// Remember a placement that followed a resident cover while its readback
    /// confirmation is still missing. The remembered `last_applied` stays the
    /// cover until the frame matches. Returns whether this is a new pending
    /// target (for bounded diagnostics).
    pub fn record_landing_attempt(&mut self, window_id: LogicalWindowId, effect: E) -> bool {
        self.pending_landings.insert(window_id, effect) != Some(effect)
    }

    pub fn pending_landing(&self, window_id: LogicalWindowId) -> Option<E> {
        self.pending_landings.get(&window_id).copied()
    }

    pub fn clear_landing_attempt(&mut self, window_id: LogicalWindowId) {
        self.pending_landings.remove(&window_id);
    }

    pub fn record_applied(&mut self, window_id: LogicalWindowId, effect: E) {
        self.last_applied.insert(window_id, effect);
        // A landed write invalidates the confirmation the compositor gave the
        // previous one: the next settled pass asks it once whether the new
        // frame really landed.
        self.compositor_confirmed.remove(&window_id);
        self.pending_landings.remove(&window_id);
    }

    pub fn record_window_facts(
        &mut self,
        window_id: LogicalWindowId,
        limits: F,
        live_frame: Option<Rect>,
    ) {
        self.window_facts
            .insert(window_id, LayoutWindowFacts { limits, live_frame });
    }

    pub fn remembered_live_frame(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.window_facts
            .get(&window_id)
            .and_then(|facts| facts.live_frame)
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
    pub fn record_mismatch(
        &mut self,
        window_id: LogicalWindowId,
        effect: E,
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

    pub fn clear_mismatch(&mut self, window_id: LogicalWindowId) {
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

impl<E: LayoutRecord, F: Copy> LayoutMemory<E, F> {
    pub fn window_facts(&self, window_id: LogicalWindowId) -> Option<LayoutWindowFacts<F>> {
        self.window_facts.get(&window_id).copied()
    }

    /// The size constraints last read for a window. Maximize exit uses them to
    /// decide whether a restored frame fits before writing it, instead of
    /// placing the window and then discovering it has to be hidden again.
    pub fn known_limits(&self, window_id: LogicalWindowId) -> Option<F> {
        self.window_facts.get(&window_id).map(|facts| facts.limits)
    }
}

/// Whether the live frame already agrees with `effect`: a hidden real window
/// compares its origin only (within [`ORIGIN_TOLERANCE`]), a visible window
/// compares the whole frame within the layout tolerances. A missing readback is
/// never in place.
pub fn layout_in_place<E: LayoutRecord>(effect: E, live_frame: Option<Rect>) -> bool {
    let Some(live) = live_frame else {
        return false;
    };
    let expected = effect.frame();
    if effect.hides_real_window() {
        return (live.origin.x - expected.origin.x).abs() <= ORIGIN_TOLERANCE
            && (live.origin.y - expected.origin.y).abs() <= ORIGIN_TOLERANCE;
    }
    rectangles_within_tolerance(expected, live)
}

#[cfg(test)]
mod tests {
    use super::{LayoutMemory, MismatchProgress, layout_in_place};
    use crate::{LogicalWindowId, Rect};

    #[test]
    fn a_missing_readback_is_never_in_place() {
        assert!(!layout_in_place(Rect::new(0.0, 0.0, 100.0, 100.0), None));
    }

    #[test]
    fn a_rect_record_compares_the_whole_frame() {
        let expected = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!(layout_in_place(expected, Some(expected)));
        assert!(!layout_in_place(
            expected,
            Some(Rect::new(2.0, 0.0, 100.0, 100.0))
        ));
    }

    #[test]
    fn a_missing_readback_never_clamps_and_a_repeated_answer_saturates() {
        let mut memory: LayoutMemory = LayoutMemory::default();
        let id = LogicalWindowId(1);
        let effect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let observed = Rect::new(5.0, 0.0, 100.0, 100.0);
        assert_eq!(
            memory.record_mismatch(id, effect, None),
            MismatchProgress::Retry { streak: 1 }
        );
        assert_eq!(
            memory.record_mismatch(id, effect, None),
            MismatchProgress::Retry { streak: 1 }
        );
        assert_eq!(
            memory.record_mismatch(id, effect, Some(observed)),
            MismatchProgress::Retry { streak: 1 }
        );
        for streak in 2..=super::CLAMPED_RETRY_LIMIT {
            let progress = memory.record_mismatch(id, effect, Some(observed));
            if streak < super::CLAMPED_RETRY_LIMIT {
                assert_eq!(progress, MismatchProgress::Retry { streak });
            } else {
                assert_eq!(
                    progress,
                    MismatchProgress::Clamped {
                        streak,
                        first: true
                    }
                );
            }
        }
        assert_eq!(
            memory.record_mismatch(id, effect, Some(observed)),
            MismatchProgress::Clamped {
                streak: super::CLAMPED_RETRY_LIMIT,
                first: false,
            }
        );
    }
}
