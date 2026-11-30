//! Slot Drag Handle hover reveal (ADR-0043 §5).
//!
//! Two pieces live here:
//!
//! - [`HandleRevealMachine`]: the pure reveal state machine. It consumes
//!   pointer-membership events ("the pointer is / is not inside the handle's
//!   visible region") and an injected clock, and owns only the debounce
//!   timing. The constants come from `spool-domain::presentation` — the
//!   single source for the 80 ms enter and 150 ms exit baselines.
//! - [`SlotHandleHover`]: the daemon's per-handle hover state: the last
//!   computed visible difference (ADR-0043 §2), the machine, and the dirty
//!   flag the recompute triggers (placement change, window-stack change,
//!   layout pass) converge on.

use spool_domain::{
    Point, ProcessId, Rect, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SlotDragHandlePlacement, SpaceId, Window, WindowId, WindowLayer,
};
use std::time::Instant;

/// The reveal state machine's states. `Entering` and `Exiting` are the debounced
/// waiting halves: the handle presents only in `Visible` and `Exiting` (the exit
/// lags the reveal, so leaving never snaps the handle away mid-crossing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RevealState {
    #[default]
    Hidden,
    Entering,
    Visible,
    Exiting,
}

/// Pure reveal state machine for one Slot Drag Handle. The caller computes
/// pointer membership against the current visible difference and feeds it as
/// events; every method takes the event time, so tests drive the clock.
#[derive(Debug, Default)]
pub(crate) struct HandleRevealMachine {
    state: RevealState,
    deadline: Option<Instant>,
}

impl HandleRevealMachine {
    /// The current state, for the state-machine tests.
    #[cfg(test)]
    pub(crate) const fn state(&self) -> RevealState {
        self.state
    }

    /// Whether the carrier should currently present the handle. `Exiting`
    /// still presents: the hide is debounced, not instant.
    pub(crate) const fn presents(&self) -> bool {
        matches!(self.state, RevealState::Visible | RevealState::Exiting)
    }

    /// The pointer crossed the visible region's boundary (or the region was
    /// recomputed under a stationary pointer). Edge jitter inside the same
    /// state keeps the running deadline instead of re-arming it, so a pointer
    /// dithering across the boundary cannot starve the reveal.
    pub(crate) fn pointer_moved(&mut self, inside: bool, now: Instant) {
        match (self.state, inside) {
            (RevealState::Hidden, true) => {
                self.state = RevealState::Entering;
                self.deadline = Some(now + SLOT_DRAG_HANDLE_ENTER_DELAY);
            }
            // A pass-through gesture never reveals, so there is nothing to
            // hide: dropping straight back to Hidden is what keeps a quick
            // crossing from flickering.
            (RevealState::Entering, false) => {
                self.state = RevealState::Hidden;
                self.deadline = None;
            }
            (RevealState::Visible, false) => {
                self.state = RevealState::Exiting;
                self.deadline = Some(now + SLOT_DRAG_HANDLE_EXIT_DELAY);
            }
            // The exit lag exists exactly for this: crossing back inside the
            // exit window cancels the hide instead of re-running the enter
            // delay, so the handle never flickers on a quick exit-and-return.
            (RevealState::Exiting, true) => {
                self.state = RevealState::Visible;
                self.deadline = None;
            }
            _ => {}
        }
    }

    /// Advance the running deadline to `now`. Presentation changes here are
    /// what the tick driver re-presents on.
    pub(crate) fn advance(&mut self, now: Instant) {
        let Some(deadline) = self.deadline else {
            return;
        };
        if now < deadline {
            return;
        }
        match self.state {
            RevealState::Entering => self.state = RevealState::Visible,
            RevealState::Exiting => self.state = RevealState::Hidden,
            _ => {}
        }
        self.deadline = None;
    }

    /// Space switches, pause, tiling-off and a vanished placement reset the
    /// hover context: hover is a pointer fact about one placement, never
    /// carried across contexts.
    pub(crate) fn reset(&mut self) {
        self.state = RevealState::Hidden;
        self.deadline = None;
    }
}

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

/// Whether `window` occludes the Slot Drag Handle's carrier.
///
/// The carrier sits at BelowNormal (ADR-0038), so every Normal-layer window
/// hides the handle pixels beneath it — other applications' windows and
/// Spool's own stand-ins alike. Windows above Normal occlude only when they
/// belong to another process: Spool's own Floating overlay is a transparent
/// carrier whose full-screen frame must not blank the difference out, while
/// a foreign floating panel really does cover the handle. Desktop-layer
/// windows are below the carrier and never occlude.
pub(crate) fn occludes_slot_handle(window: &Window, own_process: ProcessId) -> bool {
    match window.layer {
        WindowLayer::Normal => true,
        WindowLayer::Desktop => false,
        layer => layer.raw() > WindowLayer::Normal.raw() && window.pid != own_process,
    }
}

#[cfg(test)]
mod tests {
    use super::{HandleRevealMachine, RevealState, SlotHandleHover, occludes_slot_handle};
    use spool_domain::{
        Point, ProcessId, Rect, SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY,
        SlotDragHandlePlacement, WindowLayer,
    };
    use std::time::{Duration, Instant};

    fn window(layer: WindowLayer, pid: i32) -> spool_domain::Window {
        spool_domain::Window {
            id: spool_domain::WindowId(1),
            pid: ProcessId(pid),
            app_name: None,
            layer,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        }
    }

    #[test]
    fn the_debounce_constants_match_adr_0043() {
        assert_eq!(SLOT_DRAG_HANDLE_ENTER_DELAY, Duration::from_millis(80));
        assert_eq!(SLOT_DRAG_HANDLE_EXIT_DELAY, Duration::from_millis(150));
        assert!(
            SLOT_DRAG_HANDLE_EXIT_DELAY > SLOT_DRAG_HANDLE_ENTER_DELAY,
            "the exit lags the enter so a quick exit-and-return cannot flicker"
        );
    }

    #[test]
    fn the_pointer_must_dwell_through_the_enter_delay_before_the_handle_reveals() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        assert_eq!(machine.state(), RevealState::Entering);
        assert!(
            !machine.presents(),
            "an entering pointer has not yet earned the reveal"
        );
        machine.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY - Duration::from_millis(1));
        assert!(
            !machine.presents(),
            "advancing one millisecond short of the enter delay stays hidden"
        );
        machine.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        assert_eq!(machine.state(), RevealState::Visible);
        assert!(machine.presents());
    }

    #[test]
    fn a_pass_through_pointer_never_reveals() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        machine.pointer_moved(false, t0 + Duration::from_millis(10));
        assert_eq!(machine.state(), RevealState::Hidden);
        machine.advance(t0 + Duration::from_secs(10));
        assert!(
            !machine.presents(),
            "a crossing that never dwelled through the enter delay must not flash"
        );
    }

    #[test]
    fn the_handle_hides_only_after_the_pointer_lags_out_through_the_exit_delay() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        machine.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        let leave = t0 + Duration::from_millis(500);
        machine.pointer_moved(false, leave);
        assert_eq!(machine.state(), RevealState::Exiting);
        assert!(
            machine.presents(),
            "the exit window keeps presenting while it waits"
        );
        machine.advance(leave + SLOT_DRAG_HANDLE_EXIT_DELAY - Duration::from_millis(1));
        assert!(machine.presents());
        machine.advance(leave + SLOT_DRAG_HANDLE_EXIT_DELAY);
        assert_eq!(machine.state(), RevealState::Hidden);
        assert!(!machine.presents());
    }

    #[test]
    fn re_entering_inside_the_exit_window_cancels_the_hide() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        machine.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        let leave = t0 + Duration::from_millis(500);
        machine.pointer_moved(false, leave);
        machine.pointer_moved(true, leave + Duration::from_millis(50));
        assert_eq!(machine.state(), RevealState::Visible);
        assert!(
            machine.presents(),
            "the handle presents without interruption across the exit-and-return"
        );
        machine.advance(leave + SLOT_DRAG_HANDLE_EXIT_DELAY + SLOT_DRAG_HANDLE_ENTER_DELAY);
        assert!(
            machine.presents(),
            "the cancelled exit left no deadline behind to hide the handle later"
        );
    }

    #[test]
    fn resetting_the_context_hides_immediately() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        machine.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        machine.reset();
        assert_eq!(machine.state(), RevealState::Hidden);
        assert!(!machine.presents());
        machine.advance(t0 + Duration::from_secs(10));
        assert!(!machine.presents(), "reset cleared the deadline too");
    }

    #[test]
    fn edge_jitter_inside_one_state_does_not_rearm_the_deadline() {
        let mut machine = HandleRevealMachine::default();
        let t0 = Instant::now();
        machine.pointer_moved(true, t0);
        // Dithering across the boundary must not push the reveal away.
        machine.pointer_moved(false, t0 + Duration::from_millis(5));
        assert_eq!(machine.state(), RevealState::Hidden);
        machine.pointer_moved(true, t0 + Duration::from_millis(10));
        machine.pointer_moved(true, t0 + Duration::from_millis(20));
        machine.advance(t0 + Duration::from_millis(10) + SLOT_DRAG_HANDLE_ENTER_DELAY);
        assert!(
            machine.presents(),
            "re-entering re-arms once; staying inside must not re-arm again"
        );
    }

    #[test]
    fn a_fully_covered_handle_never_presents_even_with_the_machine_revealed() {
        let mut hover = SlotHandleHover::default();
        let t0 = Instant::now();
        // A region with reachable pixels: the pointer dwells and the machine
        // reveals.
        hover.adopt_region(vec![Rect::new(0.0, 0.0, 20.0, 20.0)], true, t0);
        hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        assert!(hover.presents());
        // The window stack closes over the handle: empty difference hides
        // immediately, whatever the machine was doing.
        hover.adopt_region(Vec::new(), false, t0 + Duration::from_millis(600));
        assert!(
            !hover.presents(),
            "an empty visible difference is a first-class hidden answer"
        );
        assert!(
            !hover.contains(Point::new(10.0, 10.0)),
            "no pixel of a fully covered handle is hoverable"
        );
    }

    #[test]
    fn an_unreadable_pointer_fails_closed_to_hidden() {
        let mut hover = SlotHandleHover::default();
        let t0 = Instant::now();
        hover.adopt_region(vec![Rect::new(0.0, 0.0, 20.0, 20.0)], false, t0);
        hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
        assert!(
            !hover.presents(),
            "without a pointer fact the handle stays hidden"
        );
    }

    #[test]
    fn the_placement_identity_tracks_only_geometry() {
        let mut hover = SlotHandleHover::default();
        let placement = SlotDragHandlePlacement {
            space_id: spool_domain::SpaceId(7),
            source_slot: 1,
            source_window: spool_domain::WindowId(2),
            slot_rect: Rect::new(0.0, 0.0, 400.0, 300.0),
            handle_rect: Rect::new(388.0, 6.0, 24.0, 18.0),
            visible_rects: Vec::new(),
            revealed: false,
        };
        assert!(hover.needs_recompute(&placement), "nothing observed yet");
        hover.observe_placement(&placement);
        assert!(
            !hover.needs_recompute(&placement),
            "the same geometry needs no recompute"
        );
        hover.mark_diff_dirty();
        assert!(hover.take_diff_dirty());
        assert!(
            !hover.needs_recompute(&placement),
            "the dirty flag is consumed by one recompute"
        );
        let moved = SlotDragHandlePlacement {
            handle_rect: Rect::new(388.0, 6.0, 24.0, 18.0),
            visible_rects: vec![Rect::new(400.0, 6.0, 12.0, 18.0)],
            revealed: true,
            ..placement.clone()
        };
        assert!(
            !hover.needs_recompute(&moved),
            "the identity ignores the delivered difference: it is computed, not observed"
        );
        let shifted = SlotDragHandlePlacement {
            handle_rect: Rect::new(388.0, 8.0, 24.0, 18.0),
            ..placement.clone()
        };
        assert!(
            hover.needs_recompute(&shifted),
            "a moved handle rect invalidates the old difference"
        );
    }

    #[test]
    fn occlusion_follows_the_carrier_layer_rule() {
        let own = ProcessId(42);
        assert!(occludes_slot_handle(&window(WindowLayer::Normal, 999), own));
        assert!(
            occludes_slot_handle(&window(WindowLayer::Normal, 42), own),
            "Spool's own stand-ins render above the carrier and occlude"
        );
        assert!(!occludes_slot_handle(
            &window(WindowLayer::Desktop, 999),
            own
        ));
        assert!(
            !occludes_slot_handle(&window(WindowLayer::Floating, 42), own),
            "Spool's own Floating overlay is a transparent carrier, not an occluder"
        );
        assert!(
            occludes_slot_handle(&window(WindowLayer::Floating, 999), own),
            "a foreign floating panel really covers the handle"
        );
        assert!(occludes_slot_handle(&window(WindowLayer::Dock, 999), own));
        assert!(
            !occludes_slot_handle(&window(WindowLayer::Other(-1), 999), own),
            "a BelowNormal window sits below the carrier"
        );
    }
}
