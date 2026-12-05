use super::{HandleRevealMachine, RevealState, SlotHandleHover, occludes_below_normal_carrier};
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
fn the_debounce_constants_match_the_adr_and_the_handle_spec() {
    // `.scratch/slot-drag-handle-top-center/spec.md`: the bar is a 36×10 strip
    // above the Slot's top edge, so aiming at it is the delay. A dwell gate on
    // top of that already-precise target only reads as sluggish, hence 0ms;
    // the exit keeps its 150ms lag so a quick crossing cannot flicker.
    assert_eq!(SLOT_DRAG_HANDLE_ENTER_DELAY, Duration::ZERO);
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
    assert!(occludes_below_normal_carrier(
        &window(WindowLayer::Normal, 999),
        own
    ));
    assert!(
        occludes_below_normal_carrier(&window(WindowLayer::Normal, 42), own),
        "Spool's own stand-ins render above the carrier and occlude"
    );
    assert!(!occludes_below_normal_carrier(
        &window(WindowLayer::Desktop, 999),
        own
    ));
    assert!(
        !occludes_below_normal_carrier(&window(WindowLayer::Floating, 42), own),
        "Spool's own Floating overlay is a transparent carrier, not an occluder"
    );
    assert!(
        occludes_below_normal_carrier(&window(WindowLayer::Floating, 999), own),
        "a foreign floating panel really covers the handle"
    );
    assert!(occludes_below_normal_carrier(
        &window(WindowLayer::Dock, 999),
        own
    ));
    assert!(
        !occludes_below_normal_carrier(&window(WindowLayer::Other(-1), 999), own),
        "a BelowNormal window sits below the carrier"
    );
}

// ---- Reveal region = slot_rect ∪ visible_rects (ticket 02). ----

/// The geometry of one focused Slot: a 400×300 Slot whose 36×10 handle hangs
/// entirely above it, in the top gap (`handle_rect.bottom == slot_rect.top`).
fn top_center_placement() -> SlotDragHandlePlacement {
    SlotDragHandlePlacement {
        space_id: spool_domain::SpaceId(7),
        source_slot: 0,
        source_window: spool_domain::WindowId(1),
        slot_rect: Rect::new(0.0, 100.0, 400.0, 300.0),
        handle_rect: Rect::new(182.0, 90.0, 36.0, 10.0),
        visible_rects: Vec::new(),
        revealed: false,
    }
}

#[test]
fn the_slot_content_reveals_the_handle_but_never_arms_it() {
    let mut hover = SlotHandleHover::default();
    let placement = top_center_placement();
    hover.observe_placement(&placement);
    let t0 = Instant::now();

    // A point deep inside the Slot, far from the 36×10 bar above it.
    let content_point = Point::new(200.0, 250.0);
    hover.adopt_region(vec![placement.handle_rect], false, t0);
    assert!(
        !hover.contains(content_point),
        "the hit region is the handle's own pixels only"
    );
    assert!(
        hover.reveal_contains(content_point),
        "the Slot's content is inside the reveal region"
    );

    hover.pointer_moved(content_point, t0);
    hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(
        hover.presents(),
        "0ms enter: the handle shows on the event that puts the pointer on the Slot"
    );
    assert!(
        !hover.contains(content_point),
        "a revealed handle still does not arm over window content"
    );
}

#[test]
fn moving_from_the_slot_content_onto_the_bar_keeps_the_reveal_and_arms_it() {
    let mut hover = SlotHandleHover::default();
    let placement = top_center_placement();
    hover.observe_placement(&placement);
    let t0 = Instant::now();
    hover.adopt_region(vec![placement.handle_rect], false, t0);
    hover.pointer_moved(Point::new(200.0, 250.0), t0);
    hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(hover.presents());

    // Cross the Slot's top edge onto the bar above it: still inside the
    // reveal region, now inside the hit region too.
    let bar_point = Point::new(200.0, 95.0);
    hover.pointer_moved(bar_point, t0 + Duration::from_millis(10));
    assert!(
        hover.presents(),
        "crossing onto the bar must not start an exit debounce"
    );
    assert!(
        hover.contains(bar_point),
        "the bar itself is the hit region"
    );
}

#[test]
fn a_fully_covered_handle_reveals_nothing_even_from_the_slot_content() {
    let mut hover = SlotHandleHover::default();
    let placement = top_center_placement();
    hover.observe_placement(&placement);
    let t0 = Instant::now();
    // No reachable pixel: a floating window sits over the whole bar.
    hover.adopt_region(Vec::new(), false, t0);
    hover.pointer_moved(Point::new(200.0, 250.0), t0);
    hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(
        !hover.presents(),
        "an empty difference is a first-class hidden answer, whatever the region says"
    );
    assert!(
        !hover.reveal_contains(Point::new(200.0, 250.0)),
        "the Slot half of the reveal region needs at least one reachable handle pixel"
    );
}

#[test]
fn leaving_the_slot_and_the_bar_hides_after_the_exit_delay() {
    let mut hover = SlotHandleHover::default();
    let placement = top_center_placement();
    hover.observe_placement(&placement);
    let t0 = Instant::now();
    hover.adopt_region(vec![placement.handle_rect], false, t0);
    hover.pointer_moved(Point::new(200.0, 250.0), t0);
    hover.advance(t0 + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(hover.presents());

    // Outside both halves of the reveal region.
    let leave = t0 + Duration::from_millis(500);
    hover.pointer_moved(Point::new(900.0, 700.0), leave);
    assert!(
        hover.presents(),
        "the exit window keeps the handle up while it waits"
    );
    hover.advance(leave + SLOT_DRAG_HANDLE_EXIT_DELAY - Duration::from_millis(1));
    assert!(hover.presents());
    hover.advance(leave + SLOT_DRAG_HANDLE_EXIT_DELAY);
    assert!(
        !hover.presents(),
        "150ms outside the reveal region hides it"
    );
}
