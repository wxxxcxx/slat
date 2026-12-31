//! Floating raise/focus order across Spaces and display-move refusals.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn floating_raise_is_bottom_to_top_and_active_float_is_activated() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().raised.clear();
    world.borrow_mut().activated.clear();
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(world.borrow().activated, vec![id]);
    assert_eq!(host.floating_order(), vec![legacy_surface_to_logical(id)]);
    assert!(world.borrow().raised.contains(&id));
}

#[test]
fn active_floating_settle_rejects_reentrant_focus_toggle_and_geometry() {
    let (mut host, _, _, id) = host_with_dialog();
    host.set_floating_geometry_settling_for_test(true);
    let focused_before = host.focused_window_id();
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Tiling,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), focused_before);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None }
    );
    assert_eq!(host.move_floating(FocusDirection::Right), None);
    assert_eq!(host.focused_window_id(), Some(id));
    assert!(
        host.floating_order()
            .contains(&legacy_surface_to_logical(id))
    );
}

#[test]
fn moving_a_floating_container_to_another_space_keeps_it_floating() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(9));
    host.spaces.focus_floating_window(LogicalWindowId(9));
    system_focused(&world, Some(WindowId(9)));
    host.note_focus_event(Some(WindowId(9)));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert!(
        !current_view(&host.spaces)
            .floating_layer()
            .contains(LogicalWindowId(9))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(LogicalWindowId(9))
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .is_none_or(|tree| !tree.all_window_ids().contains(&LogicalWindowId(9)))
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
}

#[test]
fn hidden_space_floating_containers_are_removed_when_their_window_closes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.add_floating_window(LogicalWindowId(9));
    assert_eq!(
        host.spaces.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            slat_platform_api::legacy::ContainerId::floating(LogicalWindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
            FocusOwner::None,
        ),
        slat_platform_api::legacy::ContainerSpaceMoveOutcome::Moved
    );
    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(9));

    let _ = host.request_reconcile();

    assert!(
        !host
            .spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(LogicalWindowId(9))
    );
}

#[test]
fn returning_to_a_space_restores_its_floating_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(77), vec![SpaceId(7)]);
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(77));
    host.spaces.focus_floating_window(LogicalWindowId(77));
    // The system focuses the floating window; the engine keeps only the event.
    system_focused(&world, Some(WindowId(77)));
    host.note_focus_event(Some(WindowId(77)));
    assert_eq!(
        host.focus_owner(),
        FocusOwner::Floating(LogicalWindowId(77))
    );

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    let activated_before_return = world.borrow().activated.len();
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert_eq!(
        host.focus_owner(),
        FocusOwner::Floating(LogicalWindowId(77))
    );
    assert_eq!(
        &world.borrow().activated[activated_before_return..],
        &[WindowId(77)]
    );
}

#[test]
fn floating_focus_rejects_display_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    floating.frame = Some(Rect::new(700.0, 100.0, 400.0, 300.0));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(700.0, 100.0, 400.0, 300.0));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.add_floating_window(LogicalWindowId(9));
    host.spaces.focus_floating_window(LogicalWindowId(9));
    system_focused(&world, Some(WindowId(9)));
    host.note_focus_event(Some(WindowId(9)));

    let memberships_before = world.borrow().spaces.clone();
    let frames_before = world.borrow().frames.clone();
    let live_reads_before = world.borrow().live_read_ids.len();
    let writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let activated_before = world.borrow().activated.clone();
    let raised_before = world.borrow().raised.clone();
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| (display.id.clone(), display.current_space))
        .collect::<Vec<_>>();
    let chain_before = current_view(&host.spaces).window_chain().clone();
    let profiles_before = host.spaces.slot_profiles();
    let current_space_before = host.spaces.current_space();
    let focus_display_before = host.focus_guard.focus_display_id.clone();
    let focus_owner_before = host.focus_owner();
    let floating_order_before = current_view(&host.spaces).floating_layer().order().to_vec();

    for target in [
        slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
        slat_platform_api::legacy::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            slat_platform_api::legacy::ContainerMoveOutcome::RequiresTilingContainer
        );
    }

    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().interactive_writes, interactive_writes_before);
    assert_eq!(world.borrow().activated, activated_before);
    assert_eq!(world.borrow().raised, raised_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| (display.id.clone(), display.current_space))
            .collect::<Vec<_>>(),
        display_spaces_before
    );
    assert_eq!(host.spaces.current_space(), current_space_before);
    assert_eq!(host.focus_guard.focus_display_id, focus_display_before);
    assert_eq!(host.focus_owner(), focus_owner_before);
    assert_eq!(current_view(&host.spaces).window_chain(), &chain_before);
    assert_eq!(host.spaces.slot_profiles(), profiles_before);
    assert_eq!(
        current_view(&host.spaces).floating_layer().order(),
        floating_order_before
    );
}
