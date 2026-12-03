use super::*;

/// ADR-0038 accepted that a handle pixel covered by a normal window is
/// neither visible nor clickable. The panel's input shape no longer decides
/// that alone: a click the WindowServer delivers to a covering window arrives
/// as a Global event, and must not arm a Split Handle or Slot Drag gesture.
/// Only a click that actually reached Spool (Local) may start one.
#[test]
fn a_click_delivered_elsewhere_does_not_start_a_handle_gesture() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.spaces
        .update_layout_config(|config| config.container_padding = 5.0);
    let _ = host.scheduler.take_for_tick();

    let split_point = Point::new(500.0, 400.0);
    let writes_before = world.borrow().writes;
    let interactive_before = world.borrow().interactive_writes;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: split_point,
    });
    assert!(
        !host.split_handle_drag.is_active(),
        "a click the WindowServer delivered to another window must not arm the Split Handle"
    );
    assert!(
        host.slot_drag.is_none(),
        "a click the WindowServer delivered to another window must not arm the Slot Drag"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: split_point,
    });
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a refused handle click must write no geometry"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before,
        "a refused handle click must not take the interactive write path"
    );

    // The same pixel through Spool still arms the handle. The pixel is the
    // handle's uncovered strip (ADR-0038 §4): in a tiled layout the source
    // window covers everything inside its own Slot, so this is the pixel a
    // user can actually reach.
    let slot_handle = slot_drag_handle(&host);
    let slot_point = slot_handle
        .click_point()
        .expect("the Slot Drag Handle keeps a reachable pixel outside the Slot");
    assert!(
        !Rect::new(
            slot_handle.slot_rect.origin.x,
            slot_handle.slot_rect.origin.y,
            slot_handle.slot_rect.size.width,
            slot_handle.slot_rect.size.height,
        )
        .contains(slot_point),
        "the armed pixel lies outside the source Slot's window rect"
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(
        host.slot_drag.is_some(),
        "a Local click on a visible handle still starts the Slot Drag"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: slot_point,
    });
}

/// The bounds inventory carries system windows as well as app windows. The
/// Space under the pointer owns a backdrop at the display frame, and the Dock
/// owns one too; the WindowServer lists both ahead of every app window.
/// Counting them as occluders refuses every candidate Slot while the gesture
/// still arms and paints its Source/Target feedback: the pointer sees blue
/// targets it can never drop on.
#[test]
fn system_windowserver_windows_never_mask_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    // System windows: on screen, the whole display frame, first in the
    // WindowServer order, and not app windows.
    for (id, owner, layer) in [
        (900, "WindowManager", WindowLayer::Other(-2_147_483_603)),
        (901, "Dock", WindowLayer::Dock),
    ] {
        let mut system_window = scripted_window(id);
        system_window.window.pid = ProcessId(9);
        system_window.window.app_name = Some(owner.into());
        system_window.window.layer = layer;
        system_window.window.cg_bounds = Some(display.frame);
        system_window.frame = Some(display.frame);
        system_window.subrole = None;
        world.borrow_mut().windows.insert(0, system_window);
        world
            .borrow_mut()
            .spaces
            .insert(WindowId(id), vec![SpaceId(7)]);
    }

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        Some(2),
        "the backdrop must not mask the target Slot under the pointer"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1)],
        "releasing over a target commits exactly one swap"
    );
    assert_eq!(
        current_view(&host.spaces).focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "the swap keeps focus following the dragged content"
    );
    assert!(
        presented_drag_state_of(&world, BackdropState::DragTargetActive),
        "the hovered target is painted as the active one"
    );
}

/// A window that is not in this Space's on-screen inventory cannot mask a
/// Slot Drag target. The bounds port reads the WindowServer's on-screen list,
/// which omits off-screen windows and the windows of other Spaces. An
/// inventory that kept them -- or that read the `OptionAll` list without an
/// on-screen filter -- would let a window the user cannot see refuse every
/// drop whose bounds it happens to cover.
#[test]
fn offscreen_and_other_space_windows_never_mask_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    // Both cover the target center exactly and are listed ahead of every app
    // window. One is off screen, the other belongs to another Known Space;
    // neither is part of this Space's on-screen inventory.
    let mut offscreen = scripted_window(40);
    offscreen.window.is_on_screen = false;
    offscreen.window.cg_bounds = Some(target_rect);
    offscreen.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, offscreen);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(40), vec![SpaceId(7)]);

    let mut other_space = scripted_window(41);
    other_space.window.cg_bounds = Some(target_rect);
    other_space.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, other_space);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(41), vec![SpaceId(8)]);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        Some(2),
        "an off-screen or other-Space window cannot mask the target Slot"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1)],
        "the release under an invisible occluder still commits the swap"
    );
}

/// The bounds inventory is read as the WindowServer's front-to-back order. A
/// Normal on-screen window listed before the target's own record covers the
/// pointer and must refuse the drop; a window listed after the target does not
/// mask it (pinned in `spool-domain::slot_drag`). This is the list-order
/// contract the Slot Drag gesture relies on.
#[test]
fn a_window_in_front_in_the_bounds_order_masks_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    let mut front = scripted_window(42);
    front.window.cg_bounds = Some(target_rect);
    front.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, front);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(7)]);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        None,
        "a window listed in front of the target covers the pointer"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "releasing over a covered Slot is a cancel, not a swap"
    );
}

#[test]
fn clicking_a_stand_in_focuses_and_activates_the_real_window() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    world.borrow_mut().activated.clear();
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().hit_test_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
}

#[test]
fn clicking_a_stand_in_outside_the_visible_space_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The engine still believes the stand-in's window is here; only the live
    // Space membership says it belongs elsewhere. A stale engine must not be
    // what keeps an activation on the pointer path safe.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_in_the_visible_space_activates_it_once() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
}

#[test]
fn clicking_a_stand_in_with_unreadable_space_membership_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_while_no_space_is_readable_does_not_activate() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), Some(vec![display]));
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_on_another_display_does_not_activate() {
    let (mut host, world) = host_with_stand_in_click_target(
        Rect::new(1000.0, 25.0, 500.0, 750.0),
        Some(side_by_side_displays(SpaceId(7), SpaceId(8))),
    );
    // Window 1 belongs to the left display's Space; the click is on the right
    // display, where another Space is visible.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7)]);

    click_pointer_at(&mut host, &world, Point::new(1400.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}
