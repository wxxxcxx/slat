//! [`OverlayReveal`]: the one entry point for the Overlay members' verdicts.
//!
//! Two public operations, one shared state:
//!
//! - [`OverlayReveal::pointer_moved`] — a pointer fact arrived: refresh the
//!   stack snapshot if a trigger fired, judge both members against it, stamp
//!   the placements, and report what the caller must deliver.
//! - [`OverlayReveal::advance`] — the engine-loop boundary: refresh the stack,
//!   re-judge the last point when a window moved under a still pointer, advance
//!   both members' exit deadlines, and report the flips.
//!
//! [`OverlayReveal::reset_context`] and [`OverlayReveal::mark_stack_dirty`] are
//! the only two state entry points besides those, so callers cannot half-clear
//! one member while leaving the other behind.

use super::divider::DividerMember;
use super::read::HandleFrameReading;
use super::slot::SlotMember;
use super::stack::OccluderSnapshot;
use super::{Gesture, RevealChange, RevealContext, RevealUpdate};
use slat_platform_api::legacy::{
    Point, Rect, SlotDragHandlePlacement, SpaceId, SplitDividerState, SplitHandlePlacement,
};
use std::time::Instant;

/// The daemon's Overlay Reveal state: one shared stack snapshot and one state
/// per member.
#[derive(Debug)]
pub(crate) struct OverlayReveal {
    snapshot: OccluderSnapshot,
    slot: SlotMember,
    dividers: DividerMember,
    /// The last point judged, so a recompute re-judges it without waiting for
    /// the next pointer event. A read failure says nothing about the pointer,
    /// so it survives an unreadable episode.
    last_point: Option<Point>,
    /// The Space the verdicts belong to. Hover is a pointer fact about one
    /// Space's members and never survives a switch.
    space: Option<SpaceId>,
    /// Whether the pointer rests on a window that must never carry a bar
    /// (a floating window, another process's window). Deliberately outside
    /// [`OverlayReveal::reset_context`]: a hover-target switch clears the
    /// reveal state but must not lose the pointer fact that produced it.
    pointer_blocked: bool,
}

impl Default for OverlayReveal {
    fn default() -> Self {
        Self {
            snapshot: OccluderSnapshot::new(),
            slot: SlotMember::new(),
            dividers: DividerMember::default(),
            last_point: None,
            space: None,
            pointer_blocked: false,
        }
    }
}

impl OverlayReveal {
    /// A recompute trigger fired (window-stack fact, the session-window poll, a
    /// completed layout pass): the shared snapshot is one event stale. This is
    /// the only dirty entry — there is no second marker to forget.
    pub(crate) fn mark_stack_dirty(&mut self) {
        self.snapshot.mark_dirty();
    }

    /// Space switch, pause, tiling-off, a hidden handle: one reset for both
    /// members, the Space binding and the last judged point. The Slot's
    /// `pointer_blocked` invariant and the shared `stack_dirty` flag survive:
    /// neither is a reveal verdict.
    pub(crate) fn reset_context(&mut self) {
        self.slot.reset();
        self.dividers.reset();
        self.last_point = None;
        self.space = None;
    }

    /// The pointer rests on a window that must never carry a bar: neither the
    /// reveal region nor the arm path counts until the pointer leaves it.
    pub(crate) fn set_pointer_blocked(&mut self, blocked: bool) {
        self.pointer_blocked = blocked;
    }

    pub(crate) const fn pointer_blocked(&self) -> bool {
        self.pointer_blocked
    }

    /// Whether the Slot Drag Handle currently presents (the interface tests'
    /// hook: production asks [`OverlayReveal::slot_accepts_drag_at`] instead).
    #[cfg(test)]
    pub(crate) fn slot_presents(&self) -> bool {
        self.slot.presents()
    }

    /// Whether a gesture acting at `point` lands on the revealed Slot Drag
    /// Handle: the handle presents and the point is in its reachable pixels.
    pub(crate) fn slot_accepts_drag_at(&self, point: Point) -> bool {
        self.slot.accepts_drag_at(point)
    }

    /// Drop only the Slot member's verdict and geometry. This is not a context
    /// reset: the caller retracts one handle delivery while the Space and the
    /// Divider verdicts stay where they are.
    pub(crate) fn reset_slot(&mut self) {
        self.slot.reset();
    }

    /// Whether either member has a reveal transition counting down. A timer
    /// must keep the tick boundary awake even when the pointer is still; the
    /// deadline is cleared only when `advance` consumes it, so the answer does
    /// not depend on `now`.
    pub(crate) fn has_active_timer(&self, _now: Instant) -> bool {
        self.slot.has_active_timer() || self.dividers.has_active_timer()
    }

    /// The earliest exit deadline the reveal machine is counting down.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        match (self.slot.next_deadline(), self.dividers.next_deadline()) {
            (Some(slot), Some(divider)) => Some(slot.min(divider)),
            (slot, divider) => slot.or(divider),
        }
    }

    /// Whether a tick has a judged point whose reusable Divider hot zones may
    /// be re-judged. Without one the tick only refreshes the shared snapshot
    /// and advances deadlines, so the caller does not enumerate displays for
    /// placements nobody judges.
    pub(crate) fn needs_divider_placements(&self) -> bool {
        self.last_point.is_some()
    }

    /// Whether any Divider holds a verdict. A cancelled gesture that held none
    /// has nothing to retract, so the caller skips the re-delivery.
    pub(crate) fn dividers_have_state(&self) -> bool {
        self.dividers.has_state()
    }

    /// Test seeding: feed the Slot member's machine against its cached reveal
    /// region, as the production pointer path judges it.
    #[cfg(test)]
    pub(crate) fn slot_pointer_moved(&mut self, point: Point, now: Instant) {
        self.last_point = Some(point);
        self.slot
            .pointer_moved(Some(point), self.pointer_blocked, now);
    }

    /// Test stepping: advance the Slot member's exit deadline only.
    #[cfg(test)]
    pub(crate) fn slot_advance(&mut self, now: Instant) {
        self.slot.advance(now);
    }

    /// Test seeding: adopt a Slot visible difference directly.
    #[cfg(test)]
    pub(crate) fn slot_adopt_region(&mut self, rects: Vec<Rect>, inside: bool, now: Instant) {
        self.slot.adopt_region(rects, inside, now);
    }

    /// The painted state of `placement`, for callers that stamp a divider
    /// without a fresh verdict pass.
    pub(crate) fn divider_state(&self, placement: &SplitHandlePlacement) -> SplitDividerState {
        self.dividers.state_for(placement)
    }

    /// The hot-zone pixels the current stack leaves reachable for `placement`,
    /// stamped onto a divider delivery (ADR-0045 §3).
    pub(crate) fn divider_visible_rects(&self, placement: &SplitHandlePlacement) -> Vec<Rect> {
        self.dividers.visible_rects_for(placement, &self.snapshot)
    }

    /// Whether `placement` may take the resize cursor or accept a press at
    /// `point`: the point is on a reachable hot-zone pixel.
    pub(crate) fn divider_reveals_at(
        &self,
        placement: &SplitHandlePlacement,
        point: Point,
    ) -> bool {
        self.dividers.reveals_at(placement, point, &self.snapshot)
    }

    /// Stamp the Slot member's verdict onto `placement` without a pointer
    /// event: a presentation pass re-delivers the resident handle with the
    /// geometry and reveal the current stack leaves it.
    ///
    /// The snapshot is re-read here only when a trigger marked it stale, so a
    /// presentation pass never adds a second read to the tick's own. `point` is
    /// the caller's fresh pointer read; `None` reads as outside and fails
    /// closed to hidden.
    pub(crate) fn present_slot<R: HandleFrameReading>(
        &mut self,
        placement: &mut SlotDragHandlePlacement,
        point: Option<Point>,
        reader: &R,
        now: Instant,
    ) -> RevealUpdate {
        // A presentation stamps the stack as it is now: the resident handle
        // must never paint a difference the current WindowServer stack
        // contradicts. This is the same single re-read the handle's own
        // recompute always did; it replaces two presenters each reading it.
        self.snapshot.mark_dirty();
        self.present_slot_from_current_stack(placement, point, reader, now)
    }

    /// Stamp the Slot verdict against the snapshot the tick already refreshed,
    /// so a per-tick full-state derivation adds no second WindowServer read.
    pub(crate) fn present_slot_from_current_stack<R: HandleFrameReading>(
        &mut self,
        placement: &mut SlotDragHandlePlacement,
        point: Option<Point>,
        reader: &R,
        now: Instant,
    ) -> RevealUpdate {
        let mut update = RevealUpdate {
            unreadable_episode_started: self.snapshot_read(reader),
            ..RevealUpdate::default()
        };
        update.slot = self
            .slot
            .judge(placement, &self.snapshot, point, self.pointer_blocked, now);
        update
    }

    /// A pointer fact arrived: judge both members against one stack read.
    pub(crate) fn pointer_moved<R: HandleFrameReading>(
        &mut self,
        ctx: RevealContext<'_>,
        point: Point,
        reader: &R,
        now: Instant,
    ) -> RevealUpdate {
        let mut update = self.enter_space(ctx.space);
        update.unreadable_episode_started = self.snapshot_read(reader);
        if self.snapshot.unreadable() {
            update.merge(self.fail_closed());
            return update;
        }
        self.last_point = Some(point);
        let gesture = ctx.gesture;
        let slot = ctx.slot;
        let dividers = ctx.dividers;
        update.slot = update
            .slot
            .strongest(self.judge_slot(slot, Some(point), gesture, now));
        update.divider =
            update
                .divider
                .strongest(self.judge_dividers(dividers, Some(point), gesture, now));
        update
    }

    /// The engine-loop boundary: re-read the stack and the pointer through the
    /// read seam, re-judge the pointer when a window moved under it, then
    /// advance both members' exit deadlines. A flip to hidden is reported even
    /// when no new placement is available.
    ///
    /// The pointer is read from [`HandleFrameReading::handle_pointer_location`]
    /// rather than trusted from the last event: a hover verdict that never
    /// hears the matching `MouseMoved` (coalesced, or landed on another
    /// application) would otherwise stay painted forever.
    pub(crate) fn advance<R: HandleFrameReading>(
        &mut self,
        ctx: RevealContext<'_>,
        reader: &R,
        now: Instant,
    ) -> RevealUpdate {
        let mut update = self.enter_space(ctx.space);
        update.unreadable_episode_started = self.snapshot_read(reader);
        if self.snapshot.unreadable() {
            update.merge(self.fail_closed());
            return update;
        }
        let gesture = ctx.gesture;
        let point = self.fresh_point(reader);
        let slot = ctx.slot;
        let dividers = ctx.dividers;
        if let Some(point) = point {
            self.last_point = Some(point);
            update.slot = update
                .slot
                .strongest(self.judge_slot(slot, Some(point), gesture, now));
            update.divider =
                update
                    .divider
                    .strongest(self.judge_dividers(dividers, Some(point), gesture, now));
        }
        if !gesture.is_active() {
            update.slot = update.slot.strongest(self.slot.advance(now));
        }
        update.divider = update
            .divider
            .strongest(self.dividers.advance(now, gesture.is_active()));
        update
    }

    /// The pointer location read on this tick. A read failure says nothing
    /// about the pointer, so the last judged point stands.
    fn fresh_point<R: HandleFrameReading>(&self, reader: &R) -> Option<Point> {
        match reader.handle_pointer_location() {
            Ok(point) => Some(point),
            Err(_) => self.last_point,
        }
    }

    fn judge_slot(
        &mut self,
        placement: Option<&mut SlotDragHandlePlacement>,
        point: Option<Point>,
        gesture: Gesture,
        now: Instant,
    ) -> RevealChange {
        if gesture.is_active() {
            let Some(placement) = placement else {
                return RevealChange::Unchanged;
            };
            // The gesture owns the pointer: the handle keeps whatever verdict
            // and geometry it had, but the placement is still stamped so a
            // delivery carries the same pixels.
            self.slot.stamp(placement);
            return RevealChange::Unchanged;
        }
        let Some(placement) = placement else {
            // No new placement: the pointer fact still judges the cached
            // reveal region, so the exit window starts and can expire.
            return self.slot.pointer_moved(point, self.pointer_blocked, now);
        };
        self.slot
            .judge(placement, &self.snapshot, point, self.pointer_blocked, now)
    }

    fn judge_dividers(
        &mut self,
        placements: Option<&mut [SplitHandlePlacement]>,
        point: Option<Point>,
        gesture: Gesture,
        now: Instant,
    ) -> RevealChange {
        let Some(point) = point else {
            return RevealChange::Unchanged;
        };
        let Some(placements) = placements else {
            // No new placement: cached hot zones still take the pointer fact.
            return self.dividers.pointer_moved(point, gesture, now);
        };
        let change = self
            .dividers
            .judge(placements, &self.snapshot, point, gesture, now);
        if gesture.is_active() {
            // A gesture holds the placed dividers; pruning under it would drop
            // the dragged entry mid-gesture.
            return change;
        }
        change.strongest(self.dividers.prune(placements))
    }

    /// Adopt `space`, dropping the previous Space's verdicts. Cheap when the
    /// Space is unchanged, which is the common case on every pointer event.
    fn enter_space(&mut self, space: SpaceId) -> RevealUpdate {
        if self.space == Some(space) {
            return RevealUpdate::default();
        }
        let mut update = RevealUpdate::default();
        if self.slot.reset() {
            update.slot = RevealChange::Hide;
        }
        if self.dividers.reset() {
            update.divider = RevealChange::Hide;
        }
        self.last_point = None;
        self.space = Some(space);
        // The new Space's dividers are judged against the same window stack
        // from the first event on, and it must not be the previous Space's.
        self.snapshot.mark_dirty();
        update
    }

    /// Refresh the snapshot if a trigger fired; returns the one-per-episode
    /// unreadable signal.
    fn snapshot_read<R: HandleFrameReading>(&mut self, reader: &R) -> bool {
        self.snapshot.refresh(reader)
    }

    /// An unreadable stack fails closed: both members drop every verdict now
    /// (the exit lag must not keep a control painted for a stack nobody could
    /// read) and the caller hides whatever was presenting.
    fn fail_closed(&mut self) -> RevealUpdate {
        let mut update = RevealUpdate::default();
        if self.slot.reset() {
            update.slot = RevealChange::Hide;
        }
        if self.dividers.reset() {
            update.divider = RevealChange::Hide;
        }
        update
    }
}
