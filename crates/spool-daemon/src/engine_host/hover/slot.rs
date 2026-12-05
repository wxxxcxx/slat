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
    visible_rects: Vec<Rect>,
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
}

impl SlotHandleHover {
    /// Whether the pointer point lies in the current visible difference.
    pub(crate) fn contains(&self, point: Point) -> bool {
        self.visible_rects.iter().any(|rect| rect.contains(point))
    }

    pub(crate) fn visible_rects(&self) -> &[Rect] {
        &self.visible_rects
    }

    /// Whether the handle should present right now: the machine has revealed
    /// it *and* at least one pixel of it is reachable.
    pub(crate) fn presents(&self) -> bool {
        self.machine.presents() && !self.visible_rects.is_empty()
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
        let inside = self.contains(point);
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
