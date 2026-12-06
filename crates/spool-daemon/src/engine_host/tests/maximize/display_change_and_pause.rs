//! Display changes, tiling toggles and Stage Manager pauses during Maximize.

use super::super::*;

#[test]
fn display_change_exits_maximize_before_rebuilding_the_current_chain() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let changed = DisplayInfo {
        visible_frame: Rect::new(0.0, 25.0, 1_440.0, 875.0),
        frame: Rect::new(0.0, 0.0, 1_440.0, 900.0),
        ..single_display_with_spaces(7, 8)
    };
    world.borrow_mut().displays = vec![changed.clone()];
    host.on_system_event(SystemEvent::DisplaysChanged);
    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(1)),
        "the state survives until its reconcile pass begins"
    );

    host.on_tick();
    assert_eq!(host.spaces.maximize_target(), None);
    assert!(!host.spaces.is_maximizing());
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "a display change clears the maximized surface"
    );
    assert!(
        surfaces.is_empty(),
        "with no gesture and no maximize the Underlay paints nothing: {surfaces:?}"
    );
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(changed.visible_frame);
    let tree = current_view(&host.spaces).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "display change rebuilds window {window:?} from the current chain"
            );
        }
    }
    assert!(
        !world
            .borrow()
            .frames
            .values()
            .any(|frame| { frame.origin.x >= 1_000.0 || frame.origin.y >= 900.0 }),
        "no window remains at the old display's offscreen corner"
    );
}

#[test]
fn display_change_ends_maximize_in_every_space_not_only_the_current_one() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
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
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 900.0, 700.0));
    }
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_some(),
        "the fixture parks Space 7 before switching away"
    );

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_none(),
        "a display topology change ends Maximize even when its Space is not current"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "Space 7's parked neighbour is restored onto the new visible area: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn display_change_without_a_maximize_does_not_cancel_one_entered_later() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();

    // A topology change while nothing is maximizing leaves no lifecycle work
    // behind: there is no Maximize of that moment for the exit to end.
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(host.spaces.maximizing_spaces().is_empty());

    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // Maximize activates its target, and later window facts mark the
    // reconcile dirty. Neither tick may apply the older topology change to
    // the Maximize the user entered after it.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(2)));
    host.on_tick();

    assert_eq!(
        host.spaces.maximize_target(),
        Some(WindowId(1)),
        "a display change that predates the Maximize must not end it"
    );
}

#[test]
fn display_change_exit_does_not_touch_a_maximize_entered_after_it() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // The Space was maximizing at the change, so the first dirty tick owns an
    // exit for it.
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_none(),
        "the topology exit ends the Maximize that existed at trigger time"
    );

    // The user presses Maximize again after the change. This state was never
    // part of the trigger snapshot, so later ticks must leave it alone.
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(2)));
    host.on_tick();

    assert_eq!(
        host.spaces
            .maximize_for_space(SpaceId(7))
            .map(|state| state.target),
        Some(WindowId(1)),
        "once the triggered exit ran, a later Maximize in the same Space stays"
    );
}

#[test]
fn toggling_tiling_off_restores_maximize_neighbours_before_dropping_layout_memory() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false,
        }
    );
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "tiling off must pull the Maximize neighbour back before Layout Memory is dropped: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
    assert!(!host.spaces.is_maximizing());
}

#[test]
fn toggling_tiling_off_exits_maximize_in_background_spaces_too() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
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
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_now = Some(WindowId(3));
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
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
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
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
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
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_now = Some(WindowId(3));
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
