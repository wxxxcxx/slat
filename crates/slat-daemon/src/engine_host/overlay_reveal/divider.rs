//! The Split Divider member: one machine per divider over the shared stack
//! snapshot (ADR-0045 §3, `.scratch/split-divider/spec.md`).
//!
//! Only the pointer's divider may hover, but every divider keeps its own exit
//! deadline. A dragging divider paints `Dragging` and reads the drag occluders
//! (the tiled windows do not move until the release, ADR-0044 §6), so its line
//! is not blanked by the very windows the release is about to move.

use super::stack::OccluderSnapshot;
use super::timing::RevealTiming;
use super::{Gesture, RevealChange, verdict_change};
use slat_platform_api::legacy::{
    NodeId, Point, Rect, SPLIT_DIVIDER_EXIT_DELAY, SplitDividerState, SplitHandlePlacement,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// A divider's hover key. Geometry is deliberately absent: a divider that
/// moves under a still pointer keeps its verdict, and one that vanished is
/// dropped by the next prune.
pub(crate) type DividerKey = (NodeId, usize);

pub(super) const fn key_of(placement: &SplitHandlePlacement) -> DividerKey {
    (placement.split_id, placement.left_child_index)
}

/// One divider's timing plus the last verdict fed into it. Re-feeding an
/// unchanged verdict would restart the exit deadline on every tick, so the
/// verdict is only delivered when it actually flips.
#[derive(Debug)]
struct DividerEntry {
    /// `0ms` enter, `SPLIT_DIVIDER_EXIT_DELAY` leave lag.
    timing: RevealTiming,
    inside: Option<bool>,
    /// The hot-zone pixels the snapshot last left reachable. A frozen member
    /// keeps them: the pointer is owned by the other member's gesture, so this
    /// divider must neither re-judge nor lose its stamp.
    visible_rects: Vec<Rect>,
    /// The Split Handle drag owns this divider: it paints `Dragging` until the
    /// gesture ends, independent of the hover timing.
    dragging: bool,
}

impl DividerEntry {
    fn new() -> Self {
        Self {
            timing: RevealTiming::new(SPLIT_DIVIDER_EXIT_DELAY),
            inside: None,
            visible_rects: Vec::new(),
            dragging: false,
        }
    }

    fn presents(&self) -> bool {
        self.dragging || (self.timing.presents() && !self.visible_rects.is_empty())
    }

    fn state(&self) -> SplitDividerState {
        if self.dragging {
            SplitDividerState::Dragging
        } else if self.presents() {
            SplitDividerState::Hover
        } else {
            SplitDividerState::Idle
        }
    }
}

/// The daemon's Split Divider hover state: one entry per divider.
#[derive(Debug, Default)]
pub(super) struct DividerMember {
    entries: BTreeMap<DividerKey, DividerEntry>,
}

impl DividerMember {
    /// The painted state of `placement`: `Idle` when the divider has no
    /// machine yet, which is also the geometry producer's default.
    pub(super) fn state_for(&self, placement: &SplitHandlePlacement) -> SplitDividerState {
        self.entries
            .get(&key_of(placement))
            .map_or(SplitDividerState::Idle, DividerEntry::state)
    }

    /// The hot-zone pixels the current stack leaves reachable for `placement`.
    ///
    /// A judged divider carries the geometry its verdict was stamped with, so a
    /// frozen member keeps exactly the pixels the platform painted. A divider
    /// with no verdict yet is measured against the snapshot here — the same
    /// difference a pointer event would compute — so a delivery before the
    /// first judgement still carries real hot-zone pixels. An unreadable stack
    /// yields nothing: a divider nobody could measure reveals nothing and
    /// shapes nothing.
    pub(super) fn visible_rects_for(
        &self,
        placement: &SplitHandlePlacement,
        stack: &OccluderSnapshot,
    ) -> Vec<Rect> {
        let key = key_of(placement);
        if let Some(entry) = self.entries.get(&key) {
            return entry.visible_rects.clone();
        }
        if stack.unreadable() {
            return Vec::new();
        }
        placement.visible_rects_against(stack.normal())
    }

    /// Whether `point` lands on a reachable hot-zone pixel of `placement`, i.e.
    /// whether the divider may take the resize cursor or accept a press.
    pub(super) fn reveals_at(
        &self,
        placement: &SplitHandlePlacement,
        point: Point,
        stack: &OccluderSnapshot,
    ) -> bool {
        self.visible_rects_for(placement, stack)
            .iter()
            .any(|rect| rect.contains(point))
    }

    /// Whether any divider holds a verdict. A cancelled gesture that held none
    /// has nothing to retract, so the caller skips the re-delivery.
    pub(super) fn has_state(&self) -> bool {
        !self.entries.is_empty()
    }

    /// Drop every verdict and cached geometry, returning whether any divider
    /// was presenting before.
    pub(super) fn reset(&mut self) -> bool {
        let was_presenting = self.any_presenting();
        self.entries.clear();
        was_presenting
    }

    /// Judge every divider against the shared snapshot and stamp the verdict
    /// onto its placement.
    ///
    /// The divider the Split Handle drag owns paints `Dragging` over the drag
    /// occluders and holds that state until the gesture ends. Any other gesture
    /// freezes the remaining entries: they keep their verdict and only
    /// re-stamp cached geometry.
    pub(super) fn judge(
        &mut self,
        placements: &mut [SplitHandlePlacement],
        stack: &OccluderSnapshot,
        point: Point,
        gesture: Gesture,
        now: Instant,
    ) -> RevealChange {
        let dragging = gesture.dragging_divider();
        let frozen = gesture.is_active();
        let was_presenting = self.any_presenting();
        let mut rects_changed = false;
        let mut states_changed = false;
        for placement in placements.iter_mut() {
            let key = key_of(placement);
            let entry = self.entries.entry(key).or_insert_with(DividerEntry::new);
            let before_state = entry.state();
            entry.dragging = dragging == Some(key);
            if entry.dragging {
                // A drag owns the pointer until it ends: hover cannot override
                // it, and the geometry must follow the drag occluders.
                entry.timing.reset();
                entry.inside = None;
                rects_changed |= entry.adopt(placement.visible_rects_against(stack.drag()));
            } else if frozen {
                // Frozen: keep the verdict and the last geometry.
            } else {
                let rects = placement.visible_rects_against(stack.normal());
                let inside = rects.iter().any(|rect| rect.contains(point));
                if entry.inside != Some(inside) {
                    entry.inside = Some(inside);
                    entry.timing.pointer_moved(inside, now);
                }
                if rects.is_empty() {
                    // Covered: fail closed now instead of waiting out the
                    // exit lag with an unreachable line.
                    entry.timing.reset();
                }
                rects_changed |= entry.adopt(rects);
            }
            entry.stamp(placement);
            states_changed |= entry.state() != before_state;
        }
        // The painted state is not just "presenting": `Hover` → `Dragging`
        // keeps the member on screen, so a caller that only watched presentation
        // would never repaint the pressed highlight.
        let change = verdict_change(was_presenting, self.any_presenting(), rects_changed);
        if states_changed {
            change.strongest(RevealChange::Present)
        } else {
            change
        }
    }

    /// The pointer fact arrived with no new placement: judge membership
    /// against every cached hot zone, so a crossing still starts (or cancels)
    /// the exit lag instead of leaving the line painted forever.
    pub(super) fn pointer_moved(
        &mut self,
        point: Point,
        gesture: Gesture,
        now: Instant,
    ) -> RevealChange {
        let dragging = gesture.dragging_divider();
        let was_presenting = self.any_presenting();
        if !gesture.is_active() {
            for (key, entry) in self.entries.iter_mut() {
                if dragging == Some(*key) || entry.visible_rects.is_empty() {
                    continue;
                }
                let inside = entry.visible_rects.iter().any(|rect| rect.contains(point));
                if entry.inside != Some(inside) {
                    entry.inside = Some(inside);
                    entry.timing.pointer_moved(inside, now);
                }
            }
        }
        verdict_change(was_presenting, self.any_presenting(), false)
    }

    /// Whether any divider holds a running exit deadline.
    pub(super) fn has_active_timer(&self) -> bool {
        self.entries
            .values()
            .any(|entry| entry.timing.has_active_timer())
    }

    /// The earliest divider exit deadline.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter_map(|entry| entry.timing.next_deadline())
            .min()
    }

    /// Advance every exit deadline. Split Handle drags hold their state
    /// through [`DividerMember::judge`], and any gesture freezes the rest.
    pub(super) fn advance(&mut self, now: Instant, gesture_active: bool) -> RevealChange {
        let was_presenting = self.any_presenting();
        if !gesture_active {
            for entry in self.entries.values_mut() {
                entry.timing.advance(now);
            }
        }
        verdict_change(was_presenting, self.any_presenting(), false)
    }

    /// Drop dividers that no longer exist. Returns a hide when a presenting
    /// divider vanished (a layout pass removed the seam under the pointer).
    pub(super) fn prune(&mut self, placements: &[SplitHandlePlacement]) -> RevealChange {
        let was_presenting = self.any_presenting();
        self.entries
            .retain(|key, _| placements.iter().any(|placement| key_of(placement) == *key));
        verdict_change(was_presenting, self.any_presenting(), false)
    }

    fn any_presenting(&self) -> bool {
        self.entries.values().any(DividerEntry::presents)
    }
}

impl DividerEntry {
    fn adopt(&mut self, rects: Vec<Rect>) -> bool {
        let changed = self.visible_rects != rects;
        self.visible_rects = rects;
        changed
    }

    fn stamp(&self, placement: &mut SplitHandlePlacement) {
        placement.visible_rects = self.visible_rects.clone();
        placement.state = self.state();
    }
}
