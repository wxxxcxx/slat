use super::*;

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

#[test]
fn gestures_freeze_the_reveal_machine() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    world.borrow_mut().hit_test_order = vec![];
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    let point = handle_hit_point(&last_slot_handle_placement(&interaction))
        .expect("an unoccluded handle has a visible centre");
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point,
    });
    // A Split Handle drag takes the pointer; motion events must not touch the
    // machine afterwards.
    let tree = host.engine.current_space_view().unwrap().spine_tree();
    let split =
        spool_domain::split_handle_placements(&tree, host.target_display().unwrap().visible_frame)
            .into_iter()
            .next()
            .expect("two windows expose one split handle");
    let split_point = Point::new(
        split.handle_rect.origin.x + split.handle_rect.size.width / 2.0,
        split.handle_rect.origin.y + split.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: split_point,
    });
    assert!(
        host.split_handle_drag.is_active(),
        "the Split Handle drag started"
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Global,
        point: split_point,
    });
    host.on_tick();
    assert!(
        last_slot_handle_placement(&interaction)
            .handle_rect
            .contains(point),
        "a frozen machine leaves the placement untouched"
    );
}

#[test]
fn tiling_off_resets_the_reveal_context() {
    let (mut host, _world, interaction, _diagnostics) = hover_handle_host();
    host.execute(EngineCommand::Toggle);
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "clear-presentation"),
        "tiling-off clears the interaction presentation: {:?}",
        interaction.events.borrow()
    );
}
