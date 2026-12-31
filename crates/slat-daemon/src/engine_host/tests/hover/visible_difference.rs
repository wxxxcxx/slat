//! The visible difference between the handle and the window stack above it.

use super::super::*;

// ---- Ticket 02: reveal region is `slot_rect ∪ visible_rects`. ----
use slat_platform_api::legacy::{SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY};

#[test]
fn the_visible_difference_follows_the_window_stack_without_polling() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let handle = last_slot_handle_placement(&interaction).handle_rect;
    // An occluder covering the handle's right half, in front of everything.
    let occluder_rect = Rect::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y,
        handle.size.width,
        handle.size.height,
    );
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        occluder_rect,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let refreshed = last_slot_handle_placement(&interaction);
    assert!(
        !refreshed.visible_rects.is_empty(),
        "the handle keeps its uncovered left half"
    );
    let visible = &refreshed.visible_rects[0];
    assert!(
        visible.size.width < handle.size.width && visible.origin.x <= handle.origin.x,
        "only the left (uncovered) half survives: {visible:?} of {handle:?}"
    );
    let point = handle_hit_point(&refreshed).expect("the left half has a centre");
    assert!(
        refreshed.handle_rect.contains(point) && !occluder_rect.contains(point),
        "the surviving pixel is handle pixels outside the occluder"
    );
}

#[test]
fn a_fully_covered_handle_carries_an_empty_difference_and_no_hoverable_pixel() {
    let (mut host, world, interaction, diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        Rect::new(0.0, 0.0, 10_000.0, 10_000.0),
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let covered = last_slot_handle_placement(&interaction);
    assert!(
        covered.visible_rects.is_empty(),
        "a handle behind a full-screen window has no reachable pixel"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("slot drag handle visibility")),
        "an empty difference is a first-class answer, not an error: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn a_pointer_inside_the_difference_enters_and_a_pass_through_never_reveals() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();
    let point = handle_hit_point(&last_slot_handle_placement(&interaction))
        .expect("an unoccluded handle has a visible centre");

    // A quick crossing: inside then out before the enter delay elapses.
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point,
    });
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: Point::new(5000.0, 5000.0),
    });
    host.on_tick();
    assert!(
        last_slot_handle_placement(&interaction)
            .handle_rect
            .contains(point),
        "the placement survives a pass-through: the machine never got to reveal"
    );
}

/// A point deep inside the focused Slot's content, far from its 36×10 bar.
fn slot_content_point(placement: &slat_platform_api::legacy::SlotDragHandlePlacement) -> Point {
    Point::new(
        placement.slot_rect.origin.x + placement.slot_rect.size.width / 2.0,
        placement.slot_rect.origin.y + placement.slot_rect.size.height / 2.0,
    )
}

#[test]
fn slot_content_reveals_the_handle_while_every_click_stays_with_the_window() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();

    let placement = last_slot_handle_placement(&interaction);
    let content = slot_content_point(&placement);
    assert!(
        !placement.handle_rect.contains(content),
        "the bar hangs above the Slot, so content is outside the hit region"
    );
    assert!(
        placement.slot_rect.contains(content),
        "the fixture point is the Slot's own content"
    );

    interaction.slot_placements.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: content,
    });
    host.on_tick();
    host.present_current_interaction();

    let revealed = last_slot_handle_placement(&interaction);
    assert!(
        revealed.revealed,
        "0ms enter: content alone reveals the handle"
    );
    assert_eq!(
        revealed.visible_rects, placement.visible_rects,
        "revealing never resizes the clickable difference"
    );
    assert!(
        !host.overlay_reveal.slot_accepts_drag_at(content),
        "a revealed handle still refuses to arm over window content"
    );
    assert!(
        host.overlay_reveal.slot_accepts_drag_at(
            handle_hit_point(&revealed).expect("an unoccluded handle has a visible centre")
        ),
        "the bar itself arms the drag"
    );
}

#[test]
fn moving_from_the_slot_content_onto_the_bar_keeps_the_handle_revealed_and_arms_it() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();

    let placement = last_slot_handle_placement(&interaction);
    let content = slot_content_point(&placement);
    let bar = handle_hit_point(&placement).expect("an unoccluded handle has a visible centre");
    assert!(
        !placement.slot_rect.contains(bar),
        "the bar is above the Slot"
    );

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: content,
    });
    host.on_tick();
    host.present_current_interaction();

    interaction.slot_placements.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: bar,
    });
    host.on_tick();
    host.present_current_interaction();

    let crossed = last_slot_handle_placement(&interaction);
    assert!(
        crossed.revealed,
        "crossing from content onto the bar never leaves the reveal region"
    );
    assert!(
        host.overlay_reveal.slot_accepts_drag_at(bar),
        "on the bar the drag arms and the OpenHand cursor can follow"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: bar,
    });
    assert!(
        host.slot_drag.is_some(),
        "the press on the bar starts the Slot Drag"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: bar,
    });
}

#[test]
fn a_floating_window_over_the_bar_keeps_its_pixels_undrawn_and_unclickable() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let bar = last_slot_handle_placement(&interaction).handle_rect;
    // A foreign floating panel covers the bar's right two thirds.
    let occluder = Rect::new(
        bar.origin.x + bar.size.width / 3.0,
        bar.origin.y,
        bar.size.width,
        bar.size.height,
    );
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Floating,
        occluder,
        false,
    )];
    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let placement = last_slot_handle_placement(&interaction);
    let covered = Point::new(
        occluder.origin.x + occluder.size.width / 2.0,
        occluder.origin.y + occluder.size.height / 2.0,
    );
    assert!(
        placement
            .visible_rects
            .iter()
            .all(|rect| !rect.contains(covered)),
        "a covered pixel is not part of the input shape: {:?}",
        placement.visible_rects
    );
    host.overlay_reveal
        .slot_pointer_moved(slot_content_point(&placement), Instant::now());
    host.overlay_reveal
        .slot_advance(Instant::now() + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(
        host.overlay_reveal.slot_accepts_drag_at(
            handle_hit_point(&placement).expect("the uncovered half has a centre")
        ),
        "the Slot's content still reveals the uncovered half of the bar"
    );
    assert!(
        !host.overlay_reveal.slot_accepts_drag_at(covered),
        "a covered pixel never arms the drag"
    );
}

#[test]
fn leaving_both_the_slot_and_the_bar_hides_after_the_exit_delay() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();

    let placement = last_slot_handle_placement(&interaction);
    let content = slot_content_point(&placement);
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: content,
    });
    host.on_tick();
    host.present_current_interaction();
    assert!(last_slot_handle_placement(&interaction).revealed);

    let leave_at = Instant::now();
    host.overlay_reveal
        .slot_pointer_moved(Point::new(5000.0, 5000.0), leave_at);
    host.overlay_reveal
        .slot_advance(leave_at + SLOT_DRAG_HANDLE_ENTER_DELAY);
    assert!(
        host.overlay_reveal.slot_accepts_drag_at(
            handle_hit_point(&placement).expect("an unoccluded handle has a visible centre")
        ),
        "the exit window keeps the handle up while it waits"
    );
    host.overlay_reveal
        .slot_advance(leave_at + SLOT_DRAG_HANDLE_EXIT_DELAY);
    assert!(
        !host.overlay_reveal.slot_accepts_drag_at(
            handle_hit_point(&placement).expect("an unoccluded handle has a visible centre")
        ),
        "150ms outside both halves of the reveal region hides the handle"
    );
}
