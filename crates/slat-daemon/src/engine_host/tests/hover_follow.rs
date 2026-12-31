//! Ticket 142: the Slot Drag Handle follows the pointer, not the focus owner.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// The handle bar of a Slot from the engine's own placement, so the test never
/// hardcodes a bar position the engine computes itself.
fn bar_center(placement: &slat_platform_api::legacy::SlotDragHandlePlacement) -> Point {
    Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    )
}

fn slot_content_center(placement: &slat_platform_api::legacy::SlotDragHandlePlacement) -> Point {
    Point::new(
        placement.slot_rect.origin.x + placement.slot_rect.size.width / 2.0,
        placement.slot_rect.origin.y + placement.slot_rect.size.height / 2.0,
    )
}

/// The placement the engine would give a specific Slot, computed through the
/// same public path the pointer drives.
fn placement_of(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    window_id: WindowId,
) -> slat_platform_api::legacy::SlotDragHandlePlacement {
    let display = host.target_display().unwrap();
    let space = host.spaces.current_space().unwrap();
    let view = current_view(&host.spaces);
    SlotDragState::handle_placement_for(
        space,
        &view.spine_tree(),
        Some(legacy_surface_to_logical(window_id)),
        view.focus_owner(host.focus_event()),
        display.visible_frame,
        slat_platform_api::legacy::InteractionPresentationSpec::default(),
    )
    .expect("the Slot exposes a handle")
}

/// D1: focus sits on window 1, the pointer moves into the *other* tiled window,
/// and window 2's bar appears above window 2 on the very first motion — window
/// 1's handle is no longer the one presented.
#[test]
fn the_handle_follows_the_pointer_into_a_non_focused_slot() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let target = placement_of(&host, WindowId(2));
    // The window stack says the pointer is over window 2's app window.
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(2),
        WindowLayer::Normal,
        target.slot_rect,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: slot_content_center(&target),
    });
    // The reveal verdict is painted on the next presentation pass, the same
    // way every other hover path settles (the content-reveal case in tests/hover/visible_difference.rs).
    host.on_tick();
    host.present_current_interaction();

    let presented = last_slot_handle_placement(&interaction);
    assert_eq!(
        presented.source_window,
        LogicalWindowId(2),
        "the bar belongs to the window under the pointer, not the focused one"
    );
    assert_eq!(
        presented.source_slot, target.source_slot,
        "the bar hangs on the hovered Slot's own index"
    );
    assert_eq!(
        presented.handle_rect, target.handle_rect,
        "the bar sits above the hovered Slot, centred on it"
    );
    assert!(
        presented.revealed,
        "0ms enter: the pointer inside the Slot's area reveals its bar"
    );
    assert!(
        presented.handle_rect.origin.y + presented.handle_rect.size.height
            <= presented.slot_rect.origin.y,
        "the bar hangs outside the Slot, above its top edge"
    );
    assert!(
        !interaction
            .slot_placements
            .borrow()
            .iter()
            .skip_while(|placement| placement.source_window != LogicalWindowId(2))
            .any(|placement| placement.source_window == LogicalWindowId(1)),
        "window 1's bar is not presented after the pointer left it: {:?}",
        interaction.slot_placements.borrow()
    );
    assert!(
        !host
            .overlay_reveal
            .slot_accepts_drag_at(slot_content_center(&target)),
        "a revealed bar still refuses to arm over window content"
    );
    assert!(
        host.overlay_reveal
            .slot_accepts_drag_at(bar_center(&presented)),
        "the hovered Slot's own bar arms the gesture"
    );
}

/// D1, second half: the gesture starts from the hovered (non-focused) Slot's
/// bar and exchanges that window, so the hovered bar is not merely decorative.
#[test]
fn a_gesture_from_a_non_focused_slots_bar_swaps_that_window() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let hovered = placement_of(&host, WindowId(2));
    let focused = placement_of(&host, WindowId(1));
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(2),
        WindowLayer::Normal,
        hovered.slot_rect,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: slot_content_center(&hovered),
    });
    let bar = bar_center(&last_slot_handle_placement(&interaction));
    assert!(
        hovered.handle_rect.contains(bar),
        "the test presses the presented bar"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: bar,
    });
    let state = host.slot_drag.as_ref().expect("the hovered bar arms");
    assert_eq!(
        state.source_window(),
        LogicalWindowId(2),
        "the press arms the hovered window, not the focused one"
    );

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: slot_content_center(&focused),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: slot_content_center(&focused),
    });

    let view = current_view(&host.spaces);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1)],
        "the drop exchanges the hovered window with the one under the pointer"
    );
    assert_eq!(
        view.focus_owner(host.focus_event()),
        FocusOwner::Tiling(LogicalWindowId(1)),
        "a hover-started gesture never moves focus"
    );
}

/// A pointer that moves off a tiled Slot onto a floating window retracts the
/// bar at once instead of leaving the previous Slot's bar hanging over the
/// floating window for the exit delay: the window under the pointer is the
/// hover judgement, and a floating window is not a Slot (ADR-0043 §2).
#[test]
fn a_floating_window_under_the_pointer_takes_the_handle_away_at_once() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let tiled = placement_of(&host, WindowId(1));
    let floating = Rect::new(
        tiled.slot_rect.origin.x + 10.0,
        tiled.slot_rect.origin.y + 10.0,
        60.0,
        60.0,
    );
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(1),
        WindowLayer::Normal,
        tiled.slot_rect,
        false,
    )];
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: slot_content_center(&tiled),
    });
    assert_eq!(
        host.slot_handle_hovered(),
        Some(LogicalWindowId(1)),
        "the pointer starts on a tiled Slot"
    );

    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Floating,
        floating,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: Point::new(
            floating.origin.x + floating.size.width / 2.0,
            floating.origin.y + floating.size.height / 2.0,
        ),
    });
    assert_eq!(
        host.slot_handle_hovered(),
        None,
        "a floating window is not a Slot, so the hover target is dropped"
    );
    host.on_tick();
    host.present_current_interaction();
    assert!(
        !last_slot_handle_placement(&interaction).revealed,
        "no bar hangs over the floating window: {:?}",
        interaction.slot_placements.borrow()
    );
}

/// A pointer that leaves every tiled Slot but stays on the desktop keeps the
/// target for the exit debounce, so the bar it just left fades instead of the
/// handle jumping to the focused Slot.
#[test]
fn the_empty_desktop_keeps_the_target_for_the_exit_debounce() {
    let (mut host, world, _interaction, _diagnostics) = hover_handle_host();
    let tiled = placement_of(&host, WindowId(2));
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(2),
        WindowLayer::Normal,
        tiled.slot_rect,
        false,
    )];
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: slot_content_center(&tiled),
    });
    assert_eq!(host.slot_handle_hovered(), Some(LogicalWindowId(2)));

    world.borrow_mut().hit_test_order.clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: Point::new(5.0, 5.0),
    });
    assert_eq!(
        host.slot_handle_hovered(),
        Some(LogicalWindowId(2)),
        "the exit debounce runs on the Slot the pointer just left"
    );
}
