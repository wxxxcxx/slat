use super::*;

#[test]
fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
    let (mut host, world, diagnostics, id) = host_with_dialog();
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Refused)
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "floating geometry write refused"
            && event.fields.get("window") == Some(&id.0.to_string())
    }));
}

#[test]
fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let clamped = Rect::new(
        before.origin.x + 10.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().clamp_frames_to = Some(clamped);
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Clamped(clamped))
    );
}

#[test]
fn floating_move_reports_no_focus_refusal_and_unreadable_geometry_without_writes() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().writes = 0;
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    host.spaces.set_focused_window(None);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    assert_eq!(world.borrow().writes, 0);

    let (mut host, world, _, id) = host_with_dialog();
    let truth = layout_truth_snapshot(&host);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = false;
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world.borrow_mut().fail_live_window_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
    world.borrow_mut().fail_live_window_for = None;
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = true;
    world.borrow_mut().frames.remove(&id);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = None;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
}

#[test]
fn floating_move_reports_clamping_and_still_writes_the_target_once() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.move_floating_by(1_000.0, 0.0),
        FloatingMoveOutcome::Clamped(Rect::new(600.0, 200.0, 400.0, 300.0))
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id].size, before.size);
}

#[test]
fn floating_move_reports_a_platform_clamp_from_the_observed_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let actual = Rect::new(350.0, 200.0, 400.0, 300.0);
    world.borrow_mut().writes = 0;
    world.borrow_mut().clamp_frames_to = Some(actual);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Clamped(actual)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id], actual);
}

#[test]
fn floating_move_fails_when_the_target_becomes_unreadable_after_the_write() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_live_after_write_for = Some(id);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 1);
    host.on_window_fact(WindowFactChange::Moved(id));
    host.on_window_fact(WindowFactChange::Resized(id));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a potentially applied write must suppress its geometry echoes even when readback failed"
    );
}

#[test]
fn subpoint_floating_moves_write_once_and_oversized_windows_keep_their_display() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(0.5, -0.25),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(
        world.borrow().frames[&id],
        Rect::new(
            before.origin.x + 0.5,
            before.origin.y - 0.25,
            before.size.width,
            before.size.height,
        )
    );

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = Some(Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(3_000.0, -3_000.0),
        FloatingMoveOutcome::Clamped(Rect::new(960.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Clamped(Rect::new(936.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(world.borrow().writes, 2);
}

#[test]
fn a_zero_floating_move_is_a_noop_and_a_platform_refusal_is_an_outcome() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(0.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(world.borrow().frames[&id], before);

    world.borrow_mut().fail_displays = false;
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
}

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
    assert_eq!(host.floating_order(), vec![id]);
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
    assert!(host.floating_order().contains(&id));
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
    host.spaces.add_floating_window(WindowId(9));
    host.spaces.focus_floating_window(WindowId(9));
    host.spaces.focus_floating_window(WindowId(9));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        !current_view(&host.spaces)
            .floating_layer()
            .contains(WindowId(9))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .is_none_or(|tree| !tree.all_window_ids().contains(&WindowId(9)))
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
    host.spaces.add_floating_window(WindowId(9));
    assert_eq!(
        host.spaces.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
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
            .contains(WindowId(9))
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
    host.spaces.add_floating_window(WindowId(77));
    host.spaces.focus_floating_window(WindowId(77));
    assert_eq!(
        host.spaces.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    let activated_before_return = world.borrow().activated.len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert_eq!(
        host.spaces.focus_owner(),
        FocusOwner::Floating(WindowId(77))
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
    host.spaces.add_floating_window(WindowId(9));
    host.spaces.focus_floating_window(WindowId(9));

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
    let focus_owner_before = host.spaces.focus_owner();
    let floating_order_before = current_view(&host.spaces).floating_layer().order().to_vec();

    for target in [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            spool_domain::ContainerMoveOutcome::RequiresTilingContainer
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
    assert_eq!(host.spaces.focus_owner(), focus_owner_before);
    assert_eq!(current_view(&host.spaces).window_chain(), &chain_before);
    assert_eq!(host.spaces.slot_profiles(), profiles_before);
    assert_eq!(
        current_view(&host.spaces).floating_layer().order(),
        floating_order_before
    );
}
