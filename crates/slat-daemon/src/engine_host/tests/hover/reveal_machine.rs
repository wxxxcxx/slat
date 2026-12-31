//! The reveal machine: pointer entry, gesture freeze and exit-delay hiding.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn the_reveal_starts_centred_on_the_standin_when_the_capture_size_is_known() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.standins.register_snapshot(
        LogicalWindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: slat_platform_api::legacy::Size::new(800.0, 400.0),
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());
    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(DomainRect::new(-200.0, -50.0, 800.0, 400.0)),
        "the 800x400 capture is centred on the 400x300 stand-in"
    );
}

#[test]
fn losing_the_pointer_space_hides_a_visible_cluster() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), true))
    );

    // A Space switch clears hover immediately; the next pointer move over the
    // now-invisible Space keeps it hidden.
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false))
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.update_standin_control_hover(close_control_center());
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false))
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
    let tree = host.spaces.current_view().unwrap().spine_tree();
    let split = slat_platform_api::legacy::split_handle_placements(
        &tree,
        host.target_display().unwrap().visible_frame,
    )
    .into_iter()
    .next()
    .expect("two windows expose one split handle");
    let split_point = Point::new(
        split.handle_rect.origin.x + split.handle_rect.size.width / 2.0,
        split.handle_rect.origin.y + split.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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
