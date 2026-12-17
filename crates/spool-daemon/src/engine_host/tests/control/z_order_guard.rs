//! The z-order guard that decides whether a stand-in click may land.

use super::super::*;
use crate::identity_bridge::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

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
        .find_map(|(node, window)| (window == LogicalWindowId(3)).then_some(node))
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
        vec![LogicalWindowId(3), LogicalWindowId(2), LogicalWindowId(1)],
        "releasing over a target commits exactly one swap"
    );
    // The commit activates the dragged window; the system reports it.
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        current_view(&host.spaces).focus_owner(host.focus_event().map(legacy_surface_to_logical)),
        FocusOwner::Tiling(LogicalWindowId(1)),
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
        .find_map(|(node, window)| (window == LogicalWindowId(3)).then_some(node))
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
        vec![LogicalWindowId(3), LogicalWindowId(2), LogicalWindowId(1)],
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
        .find_map(|(node, window)| (window == LogicalWindowId(3)).then_some(node))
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
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)],
        "releasing over a covered Slot is a cancel, not a swap"
    );
}

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The covering window lives in the pointer's Visible Space, so it really
        // is in front of the stand-in on the Space the user is looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert!(
        world.borrow().closed.is_empty(),
        "the stand-in is not topmost, so the click belongs to the window above it"
    );
    assert_eq!(world.borrow().interactive_writes, 0);
}

#[test]
fn the_z_order_guard_never_waits_for_an_ax_snapshot() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The AX inventory is invalidated for good, which is the state a press
        // almost always finds: the window writes and Space events before it
        // keep retiring the snapshot generation.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "the WindowServer order is readable, so the click dispatches"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        0,
        "the guard never waits for a fresh AX generation"
    );
}

#[test]
fn the_z_order_guard_ignores_spools_click_through_overlay() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The Floating interaction overlay covers the whole display at a higher
        // level than the stand-in, but its private WindowServer event shape
        // makes every pixel outside a handle click-through, so it cannot own
        // this press.
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 1000.0, 800.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn a_window_in_front_that_does_not_cover_the_pointer_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            // In front of the stand-in in the WindowServer order, but nowhere
            // near the control the press lands on.
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(500.0, 400.0, 200.0, 100.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window in front of the stand-in cannot own a press outside its own bounds"
    );
}

#[test]
fn a_lower_layer_window_listed_before_the_stand_in_does_not_mask() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Other(-1),
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a lower WindowServer level is below the stand-in whatever the list order"
    );
}

#[test]
fn a_window_behind_the_stand_in_does_not_mask_it() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window behind the stand-in owns no part of this press"
    );
}

#[test]
fn a_higher_layer_window_masks_the_stand_in_whatever_the_enumeration_order() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert!(
        world.borrow().closed.is_empty(),
        "the WindowServer level dominates stacking, so a floating window above masks"
    );
}

#[test]
fn a_fully_transparent_window_does_not_mask_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let mut helper = hit_test_window(
            WindowId(999),
            WindowLayer::Normal,
            DomainRect::new(0.0, 0.0, 400.0, 300.0),
            false,
        );
        // Invisible helper windows are present in the list but the WindowServer
        // skips them when it hit tests.
        helper.snapshot = Some(WindowSnapshot {
            alpha: 0.0,
            sharing_state: 0,
            raw_layer: 0,
        });
        world.hit_test_order.insert(0, helper);
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_stand_in() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.present(
        LogicalWindowId(2),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    {
        let mut world = world.borrow_mut();
        world
            .spaces
            .insert(standin_window_number(LogicalWindowId(2)), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                standin_window_number(LogicalWindowId(2)),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert!(
        world.borrow().closed.is_empty(),
        "another presented stand-in is a Spool window that owns presses, so it masks"
    );
}

#[test]
fn an_own_process_window_that_is_not_a_stand_in_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a Spool drawing window without a presented stand-in cannot own the press"
    );
}

#[test]
fn an_unreadable_window_order_fails_open_and_is_diagnosed_once() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().fail_hit_test_order = true;
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "an unreadable order must not refuse a control the user pressed"
    );

    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in control z-order unreadable")
            .count()
    };
    assert_eq!(
        count(&diagnostics),
        1,
        "the fail-open decision is diagnosed"
    );

    // The grace period of the first action ends before the next press, and the
    // same window is not diagnosed a second time.
    host.expire_standin_control_actions();
    host.update_standin_control_hover(close_control_center());
    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same window is diagnosed once, not on every press"
    );
}

/// The WindowServer on-screen list is not Space-scoped: it also contains
/// windows that belong to other Spaces at their own stacking positions. A
/// window that covers the pointer from another Space cannot own this press, so
/// it must never mask the stand-in.
#[test]
fn a_window_in_another_space_never_masks_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // In front of the stand-in and covering the pointer, but pinned to a
        // Space the user is not looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(8)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window on a different Space owns no part of this press"
    );
}
