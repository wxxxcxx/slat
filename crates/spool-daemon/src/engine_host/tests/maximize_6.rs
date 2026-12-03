use super::*;

#[test]
fn toggling_tiling_off_exits_maximize_in_background_spaces_too() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));

    world.borrow_mut().focused_window = Some(WindowId(3));
    host.spaces.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(4)));
    assert_eq!(
        host.spaces.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false,
        }
    );

    assert!(
        host.spaces.maximizing_spaces().is_empty(),
        "tiling off ends Maximize in every Known Space before Layout Memory is cleared"
    );
    let view = host.spaces.view(SpaceId(7)).unwrap();
    let tree = view.spine_tree();
    let node = tree
        .find_leaf(WindowId(1))
        .map(|(node_id, _)| node_id)
        .unwrap();
    let expected_target_frame = tree.compute_layout(display)[&node];
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected_target_frame,
        "the background Space's maximized target returns to its chain layout"
    );
    for parked in [WindowId(2), WindowId(4)] {
        assert!(
            spool_domain::frame_is_visible(world.borrow().frames[&parked], &[display]),
            "{parked:?} must return to the visible area: {:?}",
            world.borrow().frames[&parked]
        );
    }
}

#[test]
fn stage_manager_pause_after_maximize_restores_parked_neighbours_on_resume() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();

    assert!(host.effective_tiling_enabled());
    assert!(!host.spaces.is_maximizing());
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "Stage Manager resume rebuilds the parked neighbour from the chain: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn stage_manager_pause_exits_maximize_in_background_spaces_too() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));

    world.borrow_mut().focused_window = Some(WindowId(3));
    host.spaces.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(4)));
    assert_eq!(
        host.spaces.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert!(
        host.spaces.maximizing_spaces().is_empty(),
        "Stage Manager pause must exit every Space, not only the current one"
    );

    let display = host.target_display().unwrap().visible_frame;
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();
    for parked in [WindowId(2), WindowId(4)] {
        assert!(
            spool_domain::frame_is_visible(world.borrow().frames[&parked], &[display]),
            "{parked:?} must be restored before Stage Manager resumes: {:?}",
            world.borrow().frames[&parked]
        );
    }
}

#[test]
fn returning_to_maximized_space_still_restores_its_layout_and_parked_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(3)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 900.0, 700.0));
    }
    host.spaces.ensure_space(SpaceId(8));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_some(),
        "an ordinary Space switch keeps Maximize's transient state"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the Space's parked neighbour is restored on explicit exit: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn hiding_the_maximized_target_restores_parked_neighbours() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .is_hidden = true;
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .is_on_screen = false;
    }
    host.on_system_event(SystemEvent::ApplicationHidden);
    host.on_tick();

    assert!(host.spaces.maximize_for_space(SpaceId(7)).is_none());
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "hiding the maximized app restores its parked neighbours: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

/// Maximize reads the same live fact as the event path. A press inside the
/// window where the snapshot still names the previous owner must park the
/// window the user just clicked.
#[test]
fn maximize_uses_the_live_focus_fact_instead_of_the_last_snapshot() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(2)),
        "Maximize must act on the window the system focuses now, not the cached owner"
    );
}

/// A failed live read during a press must not turn the hotkey into a no-op:
/// the last published generation is the next best evidence of system focus.
#[test]
fn maximize_falls_back_to_the_cached_focus_when_the_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    world.borrow_mut().fail_focused_now = true;

    assert_eq!(
        host.system_focused_managed_window(),
        Some(WindowId(2)),
        "the snapshot generation is the fallback when the live read fails"
    );
}

#[test]
fn background_focus_adoption_respects_maximize_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert!(matches!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    ));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a transient auxiliary window must not steal the Maximize target's focus"
    );
}

/// The system focus can name a window whose representation is a parked
/// stand-in. Moving to a normal visible window must move the Focus Owner, the
/// backdrop, and the Maximize target together: all three read the same fact.
#[test]
fn focus_moves_from_a_parked_standin_to_a_visible_window_and_maximize_follows() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    // Window 1 is too large for its slot, so the layout holds a stand-in for
    // it; the system still reports it as the focused window.
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus may legitimately rest on a window shown through a stand-in"
    );

    // The user clicks the normal, visible window.
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.system_focused_managed_window(),
        Some(WindowId(2)),
        "Maximize must read the same focus fact as the backdrop"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop follows the adopted focus"
    );
}
