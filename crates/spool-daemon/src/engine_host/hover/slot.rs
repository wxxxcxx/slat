use super::machine::HandleRevealMachine;
use spool_domain::{
    Point, ProcessId, Rect, SlotDragHandlePlacement, SpaceId, Window, WindowId, WindowLayer,
};
use std::time::Instant;

/// The geometry identity of one handle placement. Hover state belongs to one
/// placement; when the focused Slot's handle moves, the old hover context
/// dies and the pointer fact must be re-established for the new rect.
#[derive(Debug, Clone, PartialEq)]
struct PlacementIdentity {
    space_id: SpaceId,
    source_slot: usize,
    source_window: WindowId,
    slot_rect: Rect,
    handle_rect: Rect,
}

impl PlacementIdentity {
    fn of(placement: &SlotDragHandlePlacement) -> Self {
        Self {
            space_id: placement.space_id,
            source_slot: placement.source_slot,
            source_window: placement.source_window,
            slot_rect: placement.slot_rect,
            handle_rect: placement.handle_rect,
        }
    }
}

/// The daemon's hover state for the current Space's Slot Drag Handle.
#[derive(Debug, Default)]
pub(crate) struct SlotHandleHover {
    machine: HandleRevealMachine,
    /// The handle's pixels the current window stack leaves visible
    /// (ADR-0043 §2). Empty means fully covered: the handle is correctly
    /// hidden and never hoverable, whatever the machine's timing says.
    /// This is the *hit* region: only these pixels arm the drag.
    visible_rects: Vec<Rect>,
    /// The source Slot's own window rect, the *reveal* region's second half
    /// (`.scratch/slot-drag-handle-top-center/spec.md`). The handle hangs
    /// above the Slot's top edge, so pointing at the Slot's content — the
    /// area the user works in — reveals the handle while staying outside the
    /// hit region, which is what keeps window clicks untouched.
    slot_rect: Option<Rect>,
    /// The placement the visible difference was computed for.
    observed: Option<PlacementIdentity>,
    /// Set by the recompute triggers (window-stack facts, session-window
    /// poll, layout pass). Consumed once at the next tick; never a poll of
    /// the window stack itself.
    diff_dirty: bool,
    /// Whether the present/hide verdict flipped since the last consumption:
    /// the re-presentation the resident handle's visibility rides on.
    verdict_flip: bool,
    /// Whether the "inventory unreadable" diagnostic has fired for the
    /// current failure episode, so one outage logs one line.
    reported_unreadable: bool,
    /// Whether the pointer rests on a window that must never carry a bar
    /// (a floating window, another process's window). Its geometry may still
    /// overlap the hovered Slot, but ADR-0043 §2 gives that window the pointer
    /// judgement, so the reveal region does not count while it holds.
    ///
    /// Deliberately outside [`SlotHandleHover::clear_context`]: a hover-target
    /// switch clears the reveal machine but must not lose the pointer fact
    /// that produced the switch.
    pointer_blocked: bool,
}

/// Whether `point` lies in the reveal region `slot_rect ∪ visible_rects`.
///
/// The Slot half only counts while at least one handle pixel is reachable:
/// a fully covered handle has nothing to reveal, and revealing it would flip
/// the machine `Visible` behind an invisible control. This is the *reveal*
/// judgement only — hit membership stays [`SlotHandleHover::contains`], which
/// never consults `slot_rect`, so window content keeps every click.
pub(crate) fn reveal_contains(
    point: Point,
    slot_rect: Option<Rect>,
    visible_rects: &[Rect],
) -> bool {
    if visible_rects.is_empty() {
        return false;
    }
    visible_rects.iter().any(|rect| rect.contains(point))
        || slot_rect.is_some_and(|slot_rect| slot_rect.contains(point))
}

impl SlotHandleHover {
    /// Whether the pointer point lies in the current visible difference: the
    /// hit region, the only one `accepts_drag_at` ever consults.
    pub(crate) fn contains(&self, point: Point) -> bool {
        self.visible_rects.iter().any(|rect| rect.contains(point))
    }

    /// Whether the pointer point lies in the reveal region, `slot_rect ∪
    /// visible_rects`.
    ///
    /// Reveal and hit are deliberately different sets: the whole Slot reveals
    /// the handle, only the handle's reachable pixels arm it. A fully covered
    /// handle (`visible_rects` empty) reveals nothing — there is no pixel to
    /// show, so hovering the Slot must not flip the machine `Visible` behind
    /// an invisible handle (ADR-0043 §2).
    pub(crate) fn reveal_contains(&self, point: Point) -> bool {
        !self.pointer_blocked && reveal_contains(point, self.slot_rect, &self.visible_rects)
    }

    pub(crate) const fn pointer_blocked(&self) -> bool {
        self.pointer_blocked
    }

    /// Whether `point` reveals a handle covering `rects` on `slot_rect`. The
    /// blocked-pointer rule lives here so every caller — the event path and
    /// the recompute path — judges the pointer the same way.
    pub(crate) fn pointer_inside(
        &self,
        point: Point,
        slot_rect: Option<Rect>,
        rects: &[Rect],
    ) -> bool {
        !self.pointer_blocked && reveal_contains(point, slot_rect, rects)
    }

    pub(crate) fn visible_rects(&self) -> &[Rect] {
        &self.visible_rects
    }

    /// Whether the handle should present right now: the machine has revealed
    /// it *and* at least one pixel of it is reachable.
    pub(crate) fn presents(&self) -> bool {
        self.machine.presents() && !self.visible_rects.is_empty()
    }

    pub(crate) fn set_pointer_blocked(&mut self, blocked: bool) {
        self.pointer_blocked = blocked;
    }

    pub(crate) fn mark_diff_dirty(&mut self) {
        self.diff_dirty = true;
    }

    pub(crate) fn take_diff_dirty(&mut self) -> bool {
        std::mem::take(&mut self.diff_dirty)
    }

    /// Whether the present/hide verdict flipped since the last consumption.
    pub(crate) fn take_verdict_flip(&mut self) -> bool {
        std::mem::take(&mut self.verdict_flip)
    }

    /// Whether the visible difference is stale for `placement` (the
    /// placement moved, or a recompute trigger fired).
    pub(crate) fn needs_recompute(&self, placement: &SlotDragHandlePlacement) -> bool {
        self.diff_dirty || self.observed.as_ref() != Some(&PlacementIdentity::of(placement))
    }

    pub(crate) fn observe_placement(&mut self, placement: &SlotDragHandlePlacement) {
        self.observed = Some(PlacementIdentity::of(placement));
        self.slot_rect = Some(placement.slot_rect);
    }

    /// Adopt a freshly computed visible difference. `pointer_inside` is the
    /// pointer's membership in `rects`; an unreadable pointer reads as
    /// outside, which fails closed to a hidden handle.
    pub(crate) fn adopt_region(&mut self, rects: Vec<Rect>, pointer_inside: bool, now: Instant) {
        let was_presenting = self.presents();
        self.visible_rects = rects;
        self.machine.pointer_moved(pointer_inside, now);
        if self.visible_rects.is_empty() {
            // No reachable pixel: present nothing regardless of machine
            // timing. An `Exiting` machine would otherwise keep a fully
            // covered handle presented for the exit delay.
            self.machine.reset();
        }
        self.note_verdict_change(was_presenting);
    }

    pub(crate) fn pointer_moved(&mut self, point: Point, now: Instant) {
        let was_presenting = self.presents();
        // Reveal membership, not hit membership: pointing anywhere in the
        // Slot shows the handle, but only the handle's own pixels arm it.
        let inside = self.reveal_contains(point);
        self.machine.pointer_moved(inside, now);
        self.note_verdict_change(was_presenting);
    }

    pub(crate) fn advance(&mut self, now: Instant) {
        let was_presenting = self.presents();
        self.machine.advance(now);
        self.note_verdict_change(was_presenting);
    }

    fn note_verdict_change(&mut self, was_presenting: bool) {
        if self.presents() != was_presenting {
            self.verdict_flip = true;
        }
    }

    /// The placement context ended (Space switch, pause, tiling-off, a
    /// hidden handle): drop the machine state *and* the cached difference,
    /// so the next present recomputes from scratch.
    pub(crate) fn clear_context(&mut self) {
        self.machine.reset();
        self.visible_rects = Vec::new();
        self.slot_rect = None;
        self.observed = None;
        self.reported_unreadable = false;
    }

    /// Drops only the observed placement identity, forcing the next present
    /// to recompute the difference. The machine state survives: a recompute
    /// is a geometry fact, not a pointer-context reset.
    pub(crate) fn clear_observed(&mut self) {
        self.observed = None;
    }

    pub(crate) fn unreadable_reported(&self) -> bool {
        self.reported_unreadable
    }

    pub(crate) fn mark_unreadable_reported(&mut self) {
        self.reported_unreadable = true;
    }

    pub(crate) fn clear_unreadable_episode(&mut self) {
        self.reported_unreadable = false;
    }
}

/// Whether `window` covers the pixels of a control carried below normal
/// windows.
///
/// Both interaction surfaces that use this rule — the Slot Drag Handle's
/// carrier and the Split Divider's line — sit at BelowNormal (ADR-0038), so
/// every Normal-layer window hides the pixels beneath it: other applications'
/// windows and Spool's own stand-ins alike. Windows above Normal occlude only
/// when they belong to another process: Spool's own Floating overlay is a
/// transparent carrier whose full-screen frame must not blank the difference
/// out, while a foreign floating panel really does cover the control.
/// Desktop-layer windows are below the carrier and never occlude.
pub(crate) fn occludes_below_normal_carrier(window: &Window, own_process: ProcessId) -> bool {
    match window.layer {
        WindowLayer::Normal => true,
        WindowLayer::Desktop => false,
        layer => layer.raw() > WindowLayer::Normal.raw() && window.pid != own_process,
    }
}

/// Whether `window` still clips a control the pointer is *dragging*.
///
/// A Split Handle drag moves the seam before the tiled windows are written
/// (ADR-0044 §6), so the not-yet-resized Normal-layer windows sit over the new
/// seam and would blank the very line the pointer is holding. Only windows
/// above the carrier that are not ordinary app windows — other applications'
/// floating panels — keep clipping; the tiled Normal windows are exactly what
/// the release is about to move. Spool's own above-Normal windows stay excluded
/// because its floating carrier is transparent and full-screen.
pub(crate) fn occludes_dragging_carrier(window: &Window, own_process: ProcessId) -> bool {
    window.layer != WindowLayer::Normal && occludes_below_normal_carrier(window, own_process)
}
