//! The reveal machine: pointer entry, gesture freeze and exit-delay hiding.

use super::super::*;

#[test]
fn the_reveal_starts_centred_on_the_standin_when_the_capture_size_is_known() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.register_snapshot(
        WindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: spool_domain::Size::new(800.0, 400.0),
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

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
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );

    // A Space switch clears hover immediately; the next pointer move over the
    // now-invisible Space keeps it hidden.
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn the_menu_waits_for_the_green_control_dwell() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.controls
        .set_menu_open_delay(std::time::Duration::from_secs(1));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    host.update_standin_control_menu();

    assert!(
        last_presented_menu(&standins).is_none(),
        "the loop boundary before the dwell elapses opens nothing"
    );

    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    host.update_standin_control_menu();
    let menu = last_presented_menu(&standins)
        .flatten()
        .expect("the dwell elapsed and the menu opened");
    assert_eq!(menu.rect, fixture_menu_layout().rect);
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].title, "进入全屏");
    assert!(menu.items[0].enabled);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "opening the menu keeps the cluster visible"
    );
}

#[test]
fn entering_the_menu_keeps_the_cluster_visible_and_leaving_the_union_closes_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.update_standin_control_hover(menu_item_center());

    assert!(
        last_presented_menu(&standins)
            .flatten()
            .expect("the menu stays open")
            .items[0]
            .hovered,
        "the row under the pointer highlights"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "moving into the menu never fades the cluster"
    );

    // Still inside the stand-in (not the menu) keeps both open as well.
    host.update_standin_control_hover(Point::new(300.0, 200.0));
    assert!(last_presented_menu(&standins).flatten().is_some());

    host.update_standin_control_hover(Point::new(900.0, 700.0));

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "leaving the stand-in ∪ menu closes the menu"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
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
