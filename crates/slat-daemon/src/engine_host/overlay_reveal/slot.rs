//! The Slot Drag Handle member: one handle's visible difference and reveal
//! verdict (ADR-0043 §2/§5).
//!
//! Reveal and hit are deliberately different sets: the whole Slot reveals the
//! handle, only the handle's reachable pixels arm it. This member owns the
//! cached difference and the shared timing primitive; the stack is read by
//! [`super::stack::OccluderSnapshot`] once for both members.

use super::geometry::reveal_contains;
use super::stack::OccluderSnapshot;
use super::timing::RevealTiming;
use super::{RevealChange, verdict_change};
use slat_platform_api::legacy::{
    Point, Rect, SLOT_DRAG_HANDLE_EXIT_DELAY, SlotDragHandlePlacement, visible_rect_difference,
};
use std::time::Instant;

/// The daemon's hover state for one Slot Drag Handle.
#[derive(Debug)]
pub(super) struct SlotMember {
    /// `0ms` enter, `SLOT_DRAG_HANDLE_EXIT_DELAY` leave lag.
    timing: RevealTiming,
    /// The handle pixels the current window stack leaves visible.
    visible_rects: Vec<Rect>,
    /// The source Slot's own window rect: the reveal region's second half. The
    /// handle hangs above the Slot's top edge, so pointing at the Slot's
    /// content reveals the handle while staying outside the hit region.
    slot_rect: Option<Rect>,
}

impl SlotMember {
    pub(super) const fn new() -> Self {
        Self {
            timing: RevealTiming::new(SLOT_DRAG_HANDLE_EXIT_DELAY),
            visible_rects: Vec::new(),
            slot_rect: None,
        }
    }

    /// Whether the handle should present right now: the timing revealed it
    /// *and* at least one pixel of it is reachable.
    pub(super) fn presents(&self) -> bool {
        self.timing.presents() && !self.visible_rects.is_empty()
    }

    /// Test seeding: adopt a visible difference directly and feed the
    /// membership the caller already judged.
    #[cfg(test)]
    pub(super) fn adopt_region(&mut self, rects: Vec<Rect>, inside: bool, now: Instant) {
        self.visible_rects = rects;
        let inside = inside && !self.visible_rects.is_empty();
        self.timing.pointer_moved(inside, now);
        if self.visible_rects.is_empty() {
            self.timing.reset();
        }
    }

    /// Whether a gesture acting at `point` lands on the handle: the member
    /// presents and the point lies in the reachable visible difference, never
    /// in the Slot's content (that half only reveals).
    pub(super) fn accepts_drag_at(&self, point: Point) -> bool {
        self.presents() && self.visible_rects.iter().any(|rect| rect.contains(point))
    }

    /// Drop the member to hidden and forget its geometry, returning whether it
    /// was presenting before.
    pub(super) fn reset(&mut self) -> bool {
        let was_presenting = self.presents();
        self.timing.reset();
        self.visible_rects.clear();
        self.slot_rect = None;
        was_presenting
    }

    /// Refresh the visible difference from the shared snapshot, feed pointer
    /// membership, and stamp the verdict onto `placement`.
    ///
    /// A fully covered handle (`visible_rects` empty) reveals nothing: there
    /// is no pixel to show, so hovering the Slot must not flip the machine
    /// `Visible` behind an invisible handle (ADR-0043 §2).
    pub(super) fn judge(
        &mut self,
        placement: &mut SlotDragHandlePlacement,
        stack: &OccluderSnapshot,
        point: Option<Point>,
        pointer_blocked: bool,
        now: Instant,
    ) -> RevealChange {
        let was_presenting = self.presents();
        // An unreadable stack fails closed to an empty difference: a handle
        // nobody could measure reveals nothing and shapes nothing.
        let rects = if stack.unreadable() {
            Vec::new()
        } else {
            visible_rect_difference(placement.handle_rect, stack.normal())
        };
        let rects_changed = self.visible_rects != rects;
        self.slot_rect = Some(placement.slot_rect);
        self.visible_rects = rects;
        self.feed(point, pointer_blocked, now);
        self.stamp(placement);
        verdict_change(was_presenting, self.presents(), rects_changed)
    }

    /// The pointer fact arrived with no new placement: judge membership
    /// against the cached reveal region, so a pass through the exit window
    /// still starts (or cancels) the hide.
    pub(super) fn pointer_moved(
        &mut self,
        point: Option<Point>,
        pointer_blocked: bool,
        now: Instant,
    ) -> RevealChange {
        let was_presenting = self.presents();
        self.feed(point, pointer_blocked, now);
        verdict_change(was_presenting, self.presents(), false)
    }

    /// Feed pointer membership. A fully covered handle (`visible_rects` empty)
    /// presents nothing regardless of timing: an exiting member would
    /// otherwise keep a covered handle presented for the exit lag.
    fn feed(&mut self, point: Option<Point>, pointer_blocked: bool, now: Instant) {
        if self.visible_rects.is_empty() {
            self.timing.reset();
            return;
        }
        let inside = point.is_some_and(|point| {
            !pointer_blocked && reveal_contains(point, self.slot_rect, &self.visible_rects)
        });
        self.timing.pointer_moved(inside, now);
    }

    /// Whether this member's exit deadline is still armed.
    pub(super) const fn has_active_timer(&self) -> bool {
        self.timing.has_active_timer()
    }

    /// The instant this member's exit deadline expires.
    pub(super) const fn next_deadline(&self) -> Option<Instant> {
        self.timing.next_deadline()
    }

    /// Advance the running exit deadline. The verdict flips here once the lag
    /// expires, which is what the caller hides on.
    pub(super) fn advance(&mut self, now: Instant) -> RevealChange {
        let was_presenting = self.presents();
        self.timing.advance(now);
        verdict_change(was_presenting, self.presents(), false)
    }

    /// Stamped verdict for a re-delivery with no new geometry: the handle's
    /// pixels and whether it presents.
    pub(super) fn stamp(&self, placement: &mut SlotDragHandlePlacement) {
        placement.visible_rects = self.visible_rects.clone();
        placement.revealed = self.presents();
    }
}
