//! Interface-level deterministic tests for [`OverlayReveal`]
//! (`.scratch/overlay-reveal/spec.md` Q4). Every test drives the module
//! through its public interface only: the read seam, the injected clock, the
//! explicit gesture, and the declarative result.

use super::divider::key_of;
use super::read::HandleFrameReading;
use super::reveal::OverlayReveal;
use super::{Gesture, RevealChange, RevealContext, RevealUpdate};
use slat_core::SplitOrientation;
use slat_platform_api::legacy::LogicalWindowId;
use slat_platform_api::legacy::{
    NodeId, Point, ProcessId, ReadError, Rect, SLOT_DRAG_HANDLE_EXIT_DELAY,
    SPLIT_DIVIDER_EXIT_DELAY, SlotDragHandlePlacement, SpaceId, SplitDividerState,
    SplitHandlePlacement, Window, WindowId, WindowLayer,
};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

const SPACE: SpaceId = SpaceId(7);
const NEXT_SPACE: SpaceId = SpaceId(8);

/// The source Slot's handle hangs above its top edge; 36×10 strip.
fn slot_placement() -> SlotDragHandlePlacement {
    SlotDragHandlePlacement {
        space_id: SPACE,
        source_slot: 0,
        source_window: LogicalWindowId(11),
        slot_rect: Rect::new(400.0, 110.0, 100.0, 120.0),
        handle_rect: Rect::new(432.0, 100.0, 36.0, 10.0),
        visible_rects: Vec::new(),
        revealed: false,
    }
}

/// A vertical seam at x = 500: 12pt wide, 750pt tall.
fn divider_placement() -> SplitHandlePlacement {
    SplitHandlePlacement {
        split_id: NodeId(3),
        left_child_index: 0,
        orientation: SplitOrientation::Horizontal,
        handle_rect: Rect::new(494.0, 25.0, 12.0, 750.0),
        parent_rect: Rect::new(0.0, 25.0, 1000.0, 750.0),
        available_length: 1000.0,
        state: SplitDividerState::Idle,
        seam_gap: 12.0,
        visible_rects: Vec::new(),
    }
}

fn handle_point() -> Point {
    Point::new(440.0, 105.0)
}

fn slot_point() -> Point {
    Point::new(450.0, 150.0)
}

fn seam_point() -> Point {
    Point::new(500.0, 400.0)
}

/// A point outside every member's reveal region.
fn far_point() -> Point {
    Point::new(900.0, 900.0)
}

fn own_pid() -> ProcessId {
    ProcessId(std::process::id() as i32)
}

fn window(rect: Rect, layer: WindowLayer, pid: ProcessId) -> Window {
    Window {
        id: WindowId(9),
        pid,
        app_name: None,
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(rect),
    }
}

/// A window stack that counts reads and can flip between readable and
/// unreadable, standing in for the desktop port.
struct Stack {
    windows: RefCell<Vec<Window>>,
    /// What the port reports for the pointer right now. A coalesced
    /// `MouseMoved` shows up here and nowhere else.
    pointer: Cell<Point>,
    unreadable: Cell<bool>,
    reads: Cell<usize>,
}

impl Stack {
    fn readable(windows: Vec<Window>) -> Self {
        Self {
            windows: RefCell::new(windows),
            pointer: Cell::new(far_point()),
            unreadable: Cell::new(false),
            reads: Cell::new(0),
        }
    }

    fn set_windows(&self, windows: Vec<Window>) {
        self.windows.replace(windows);
    }

    fn set_unreadable(&self, unreadable: bool) {
        self.unreadable.set(unreadable);
    }

    fn set_pointer(&self, point: Point) {
        self.pointer.set(point);
    }

    fn reads(&self) -> usize {
        self.reads.get()
    }
}

impl HandleFrameReading for Stack {
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        self.reads.set(self.reads.get() + 1);
        if self.unreadable.get() {
            return Err(ReadError::Unavailable("synthetic".into()));
        }
        Ok(self.windows.borrow().clone())
    }

    fn handle_pointer_location(&self) -> Result<Point, ReadError> {
        Ok(self.pointer.get())
    }
}

fn pointer(
    reveal: &mut OverlayReveal,
    stack: &Stack,
    gesture: Gesture,
    slot: Option<&mut SlotDragHandlePlacement>,
    dividers: Option<&mut [SplitHandlePlacement]>,
    point: Point,
    now: Instant,
) -> RevealUpdate {
    // A real event and the port's pointer read agree; the helper keeps them in
    // step so a later `advance` re-judges the same location.
    stack.set_pointer(point);
    reveal.pointer_moved(
        RevealContext {
            space: SPACE,
            gesture,
            slot,
            dividers,
        },
        point,
        stack,
        now,
    )
}

fn advance(
    reveal: &mut OverlayReveal,
    stack: &Stack,
    gesture: Gesture,
    slot: Option<&mut SlotDragHandlePlacement>,
    dividers: Option<&mut [SplitHandlePlacement]>,
    now: Instant,
) -> RevealUpdate {
    reveal.advance(
        RevealContext {
            space: SPACE,
            gesture,
            slot,
            dividers,
        },
        stack,
        now,
    )
}

#[test]
fn one_stack_read_serves_both_members() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    let update = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    assert_eq!(stack.reads(), 1, "one pass reads the window stack once");
    assert_eq!(update.slot, RevealChange::Present);
    // The divider was judged against the same read even though the pointer is
    // not on its seam: the geometry is stamped from the one shared snapshot.
    assert_eq!(
        dividers[0].visible_rects,
        vec![divider_placement().handle_rect]
    );

    let again = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(
        stack.reads(),
        1,
        "an unmarked snapshot is served from cache"
    );
    assert_eq!(again.slot, RevealChange::Unchanged);

    reveal.mark_stack_dirty();
    let dirty = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_millis(2),
    );
    assert_eq!(stack.reads(), 2, "the one dirty entry re-reads once");
    assert_eq!(dirty.slot, RevealChange::Unchanged);
}

#[test]
fn the_two_members_never_overwrite_each_other() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    assert!(reveal.slot_presents());

    // Moving onto the divider must not retract the Slot's verdict.
    let on_seam = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(on_seam.divider, RevealChange::Present);
    assert_eq!(on_seam.slot, RevealChange::Unchanged);
    assert!(reveal.slot_presents(), "the Slot keeps presenting");
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // ...and moving back onto the Slot must not retract the divider's.
    let on_slot = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        slot_point(),
        t0 + Duration::from_millis(2),
    );
    assert_eq!(on_slot.slot, RevealChange::Unchanged);
    assert_eq!(on_slot.divider, RevealChange::Unchanged);
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Hover,
        "the divider keeps its exit window while the Slot presents"
    );
}

#[test]
fn the_slot_exit_lag_is_150ms_and_a_return_cancels_the_hide() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0,
    );
    assert!(reveal.slot_presents());

    let leave = t0 + Duration::from_millis(500);
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        far_point(),
        leave,
    );
    assert!(reveal.slot_presents(), "the exit window keeps presenting");
    assert_eq!(SLOT_DRAG_HANDLE_EXIT_DELAY, Duration::from_millis(150));

    let short = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        leave + SLOT_DRAG_HANDLE_EXIT_DELAY - Duration::from_millis(1),
    );
    assert_eq!(short.slot, RevealChange::Unchanged);
    assert!(reveal.slot_presents());

    let expired = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        leave + SLOT_DRAG_HANDLE_EXIT_DELAY,
    );
    assert_eq!(expired.slot, RevealChange::Hide);
    assert!(!reveal.slot_presents());

    // A pointer crossing back inside the exit window cancels the hide and
    // re-presents on the same event (0ms enter).
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        leave + Duration::from_millis(20),
    );
    assert!(reveal.slot_presents());
    let later = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        leave + SLOT_DRAG_HANDLE_EXIT_DELAY + Duration::from_millis(1),
    );
    assert_eq!(later.slot, RevealChange::Unchanged);
    assert!(reveal.slot_presents());
}

#[test]
fn the_divider_exit_lag_is_120ms_and_a_return_cancels_the_hide() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    let leave = t0 + Duration::from_millis(400);
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        handle_point(),
        leave,
    );
    assert_eq!(SPLIT_DIVIDER_EXIT_DELAY, Duration::from_millis(120));
    let short = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        leave + SPLIT_DIVIDER_EXIT_DELAY - Duration::from_millis(1),
    );
    assert_eq!(short.divider, RevealChange::Unchanged);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // Returning inside the window cancels the pending hide.
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        leave + Duration::from_millis(30),
    );
    let expired = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        leave + SPLIT_DIVIDER_EXIT_DELAY + Duration::from_millis(1),
    );
    assert_eq!(expired.divider, RevealChange::Unchanged);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // Leaving again and waiting out the full lag hides it.
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        handle_point(),
        leave + Duration::from_millis(50),
    );
    let hidden = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        leave + Duration::from_millis(50) + SPLIT_DIVIDER_EXIT_DELAY,
    );
    assert_eq!(hidden.divider, RevealChange::Hide);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
}

#[test]
fn a_slot_drag_freezes_the_divider_hover() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // The Slot drag owns the pointer: the divider neither re-judges nor
    // advances, so a long hold cannot expire its hover.
    let frozen = pointer(
        &mut reveal,
        &stack,
        Gesture::SlotDrag,
        None,
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(frozen.divider, RevealChange::Unchanged);
    let later = advance(
        &mut reveal,
        &stack,
        Gesture::SlotDrag,
        None,
        Some(dividers.as_mut_slice()),
        t0 + Duration::from_secs(5),
    );
    assert_eq!(later.divider, RevealChange::Unchanged);
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Hover,
        "the divider hover is frozen while the Slot drag holds the pointer"
    );

    // Releasing the gesture re-judges: the pointer is on the Slot, so the
    // divider's exit window starts now instead of having expired under it.
    let released = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_secs(5) + Duration::from_millis(1),
    );
    assert_eq!(released.divider, RevealChange::Unchanged);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);
}

#[test]
fn a_split_handle_drag_freezes_the_slot_hover_and_paints_the_dragged_divider() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let key = key_of(&divider_placement());
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    assert!(reveal.slot_presents());

    let dragging = pointer(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(dragging.divider, RevealChange::Present);
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Dragging
    );
    assert_eq!(dragging.slot, RevealChange::Unchanged);
    assert!(
        reveal.slot_presents(),
        "the Slot hover is frozen while the divider drag holds the pointer"
    );

    let later = advance(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        t0 + Duration::from_secs(5),
    );
    assert!(reveal.slot_presents());
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Dragging
    );
    assert_eq!(later.slot, RevealChange::Unchanged);
}

#[test]
fn reset_context_clears_both_members_and_keeps_pointer_blocked() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    assert!(reveal.slot_presents());

    reveal.set_pointer_blocked(true);
    reveal.mark_stack_dirty();
    reveal.reset_context();
    assert!(!reveal.slot_presents(), "the Slot verdict is dropped");
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
    assert!(
        reveal.pointer_blocked(),
        "the pointer fact survives the reset"
    );

    // The shared dirty flag survives too: the next pass re-reads the stack.
    let again = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(stack.reads(), 2, "reset_context does not clear stack_dirty");
    assert_eq!(again.slot, RevealChange::Unchanged);
    assert!(!reveal.slot_presents(), "a blocked pointer never reveals");

    reveal.set_pointer_blocked(false);
    let unblocked = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0 + Duration::from_millis(2),
    );
    assert_eq!(unblocked.slot, RevealChange::Present);
}

#[test]
fn a_flip_to_hidden_is_reported_without_a_new_placement() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert!(reveal.slot_presents());
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // No placement is available on this pass: the caller still gets an
    // explicit hide instead of a silent drop.
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        far_point(),
        t0,
    );
    let expired = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        None,
        t0 + SLOT_DRAG_HANDLE_EXIT_DELAY,
    );
    assert_eq!(expired.slot, RevealChange::Hide);
    assert_eq!(expired.divider, RevealChange::Hide);
    assert!(
        !expired.unreadable_episode_started,
        "a readable stack reports nothing"
    );
}

#[test]
fn an_unreadable_stack_fails_closed_and_reports_one_episode() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert!(reveal.slot_presents());
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    stack.set_unreadable(true);
    reveal.mark_stack_dirty();
    let first = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(
        super::stack::UNREADABLE_MESSAGE,
        "overlay reveal visibility unreadable"
    );
    assert!(first.unreadable_episode_started, "the outage reports once");
    assert_eq!(first.slot, RevealChange::Hide);
    assert_eq!(first.divider, RevealChange::Hide);
    assert!(!reveal.slot_presents());
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);

    reveal.mark_stack_dirty();
    let second = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        t0 + Duration::from_millis(2),
    );
    assert!(
        !second.unreadable_episode_started,
        "the same failure episode reports exactly once"
    );
    assert_eq!(stack.reads(), 3);

    stack.set_unreadable(false);
    reveal.mark_stack_dirty();
    let recovered = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0 + Duration::from_millis(3),
    );
    assert!(!recovered.unreadable_episode_started);
    assert_eq!(recovered.slot, RevealChange::Present);
    assert!(reveal.slot_presents());
}

#[test]
fn the_occlusion_layers_reach_both_members_through_the_shared_snapshot() {
    // Slat's own above-Normal carrier is transparent: it occludes nothing.
    let stack = Stack::readable(vec![window(
        slot_placement().handle_rect,
        WindowLayer::Floating,
        own_pid(),
    )]);
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let t0 = Instant::now();
    let own = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0,
    );
    assert_eq!(
        own.slot,
        RevealChange::Present,
        "its own floating panel never occludes"
    );

    // A foreign floating panel really does cover the control.
    stack.set_windows(vec![window(
        slot_placement().handle_rect,
        WindowLayer::Floating,
        ProcessId(9),
    )]);
    reveal.mark_stack_dirty();
    let foreign = pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(foreign.slot, RevealChange::Hide);
    assert!(!reveal.slot_presents());

    // Every Normal-layer window hides the pixels beneath it, and the visible
    // difference keeps only the reachable half.
    stack.set_windows(vec![window(
        Rect::new(432.0, 100.0, 18.0, 10.0),
        WindowLayer::Normal,
        ProcessId(9),
    )]);
    reveal.mark_stack_dirty();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        None,
        handle_point(),
        t0 + Duration::from_millis(2),
    );
    assert_eq!(
        slot.visible_rects,
        vec![Rect::new(450.0, 100.0, 18.0, 10.0)],
        "the Normal window clips the covered half"
    );

    // A dragging divider reads the drag occluders instead: the not-yet-moved
    // Normal windows must not blank the line the pointer is holding.
    let stack = Stack::readable(vec![window(
        divider_placement().handle_rect,
        WindowLayer::Normal,
        ProcessId(9),
    )]);
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let key = key_of(&divider_placement());
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
    let drag = pointer(
        &mut reveal,
        &stack,
        Gesture::SplitHandleDrag(key),
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(drag.divider, RevealChange::Present);
    assert_eq!(
        reveal.divider_state(&dividers[0]),
        SplitDividerState::Dragging
    );
    assert_eq!(
        dividers[0].visible_rects,
        vec![divider_placement().handle_rect],
        "drag occluders exclude the Normal windows the release will move"
    );
}

#[test]
fn advance_re_judges_the_pointer_read_from_the_seam() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    // The leave event was coalesced: only the port knows the pointer moved.
    stack.set_pointer(handle_point());
    let leaving = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        t0 + Duration::from_millis(1),
    );
    assert_eq!(leaving.divider, RevealChange::Unchanged);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    let expired = advance(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        t0 + SPLIT_DIVIDER_EXIT_DELAY + Duration::from_millis(1),
    );
    assert_eq!(expired.divider, RevealChange::Hide);
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Idle);
}

#[test]
fn a_space_switch_drops_both_members() {
    let stack = Stack::readable(Vec::new());
    let mut reveal = OverlayReveal::default();
    let mut slot = slot_placement();
    let mut dividers = vec![divider_placement()];
    let t0 = Instant::now();
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        Some(&mut slot),
        Some(dividers.as_mut_slice()),
        handle_point(),
        t0,
    );
    pointer(
        &mut reveal,
        &stack,
        Gesture::None,
        None,
        Some(dividers.as_mut_slice()),
        seam_point(),
        t0,
    );
    assert!(reveal.slot_presents());
    assert_eq!(reveal.divider_state(&dividers[0]), SplitDividerState::Hover);

    let switched = reveal.pointer_moved(
        RevealContext {
            space: NEXT_SPACE,
            gesture: Gesture::None,
            slot: Some(&mut slot),
            dividers: Some(dividers.as_mut_slice()),
        },
        handle_point(),
        &stack,
        t0 + Duration::from_millis(1),
    );
    assert_eq!(switched.slot, RevealChange::Hide);
    assert_eq!(switched.divider, RevealChange::Hide);
    assert_eq!(stack.reads(), 2, "a Space switch re-reads the stack once");
}
