//! The Split Divider member: one machine per divider over the shared stack
//! snapshot (ADR-0045 §3, `.scratch/split-divider/spec.md`).
//!
//! Only the pointer's divider may hover, but every divider keeps its own exit
//! deadline. A dragging divider paints `Dragging` and reads the drag occluders
//! (the tiled windows do not move until the release, ADR-0044 §6), so its line
//! is not blanked by the very windows the release is about to move.

use super::RevealChange;
use super::stack::OccluderSnapshot;
use super::timing::RevealTiming;
use spool_domain::{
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
    /// Whether any divider holds a verdict.
    pub(super) fn has_state(&self) -> bool {
        !self.entries.is_empty()
    }

    /// The painted state of `placement`: `Idle` when the divider has no
    /// machine yet, which is also the geometry producer's default.
    pub(super) fn state_for(&self, placement: &SplitHandlePlacement) -> SplitDividerState {
        self.entries
            .get(&key_of(placement))
            .map_or(SplitDividerState::Idle, DividerEntry::state)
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
    /// `dragging` is the divider the Split Handle drag owns: it paints
    /// `Dragging` over the drag occluders and holds that state until the
    /// gesture ends. `frozen` means another member's gesture owns the pointer:
    /// the entry keeps its verdict and only re-stamps cached geometry.
    pub(super) fn judge(
        &mut self,
        placements: &mut [SplitHandlePlacement],
        stack: &OccluderSnapshot,
        point: Point,
        dragging: Option<DividerKey>,
        frozen: bool,
        now: Instant,
    ) -> RevealChange {
        let was_presenting = self.any_presenting();
        let mut rects_changed = false;
        for placement in placements.iter_mut() {
            let key = key_of(placement);
            let entry = self.entries.entry(key).or_insert_with(DividerEntry::new);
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
        }
        self.change(was_presenting, rects_changed)
    }

    /// The pointer fact arrived with no new placement: judge membership
    /// against every cached hot zone, so a crossing still starts (or cancels)
    /// the exit lag instead of leaving the line painted forever.
    pub(super) fn pointer_moved(
        &mut self,
        point: Point,
        dragging: Option<DividerKey>,
        frozen: bool,
        now: Instant,
    ) -> RevealChange {
        let was_presenting = self.any_presenting();
        if !frozen {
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
        self.change(was_presenting, false)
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
        self.change(was_presenting, false)
    }

    /// Drop dividers that no longer exist. Returns a hide when a presenting
    /// divider vanished (a layout pass removed the seam under the pointer).
    pub(super) fn prune(&mut self, placements: &[SplitHandlePlacement]) -> RevealChange {
        let was_presenting = self.any_presenting();
        self.entries
            .retain(|key, _| placements.iter().any(|placement| key_of(placement) == *key));
        self.change(was_presenting, false)
    }

    /// Test access: whether a divider entry exists for `placement`.
    #[cfg(test)]
    pub(super) fn contains(&self, placement: &SplitHandlePlacement) -> bool {
        self.entries.contains_key(&key_of(placement))
    }

    fn any_presenting(&self) -> bool {
        self.entries.values().any(DividerEntry::presents)
    }

    fn change(&self, was_presenting: bool, rects_changed: bool) -> RevealChange {
        let presenting = self.any_presenting();
        if was_presenting && !presenting {
            RevealChange::Hide
        } else if presenting && (!was_presenting || rects_changed) {
            RevealChange::Present
        } else {
            RevealChange::Unchanged
        }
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
