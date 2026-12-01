use super::*;

#[test]
fn closing_the_maximized_target_restores_parked_neighbours_and_chain_focus() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(host.engine.parks_real_window(WindowId(2)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(host.engine.maximize_target(), None);
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "closing the maximized target clears its surface"
    );
    let expected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1_000.0, 750.0));
    let node = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(2))
        .map(|(node_id, _)| node_id)
        .expect("Window 2 remains in the chain");
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        expected.get(&node),
        "the parked neighbour returns to its rebuilt chain slot"
    );
    assert!(
        !host.engine.parks_real_window(WindowId(2)),
        "closing the target leaves no residual offscreen effect for the neighbour"
    );
    assert!(
        spool_domain::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[Rect::new(0.0, 0.0, 1_000.0, 800.0)]
        ),
        "the neighbour is back on screen, not at the old park frame {parked:?}"
    );
}

#[test]
fn graceful_restore_moves_a_window_parked_by_maximize_back_on_screen() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(host.graceful_restore(), 0);
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "shutdown must pull Maximize's temporarily parked neighbour back on screen: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn daemon_restart_does_not_reuse_maximize_state_and_startup_lays_out_all_windows() {
    let world = Rc::new(RefCell::new(TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        limits: HashMap::from([
            (WindowId(1), WindowLimits::unconstrained()),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        reject_presses_for: None,
        closed: Vec::new(),
        events: Rc::new(RefCell::new(Vec::new())),
    }));

    let make_host = || {
        EngineHost::new(
            // The restart layout asserts the instant baseline; the transition
            // timeline has its own dedicated tests (ticket 02).
            LayoutConfig {
                layout_transition_animation: false,
                ..LayoutConfig::default()
            },
            EngineHostDependencies {
                desktop: TestDesktop(world.clone()),
                writer: TestWriter(world.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(TestStandIns::default()),
                    Box::new(TestBackdrop(world.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        )
    };

    {
        let mut before = make_host();
        before.start();
        world.borrow_mut().focused_window = Some(WindowId(1));
        before.engine.set_focused_window(Some(WindowId(1)));
        assert_eq!(
            before.execute(EngineCommand::Maximize),
            EngineCommandResult::Maximized {
                outcome: spool_domain::MaximizeOutcome::Entered,
            }
        );
    }

    world.borrow_mut().focused_window = None;
    let mut after = make_host();
    after.start();
    assert!(after.engine.maximize_target().is_none());
    assert!(!after.engine.is_maximizing());
    let display = after.target_display().unwrap().visible_frame;
    let layouts = current_view(&after.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&after.engine).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "restart rebuilds window {window:?} from the chain"
            );
        }
    }
}

#[test]
fn refused_maximize_exit_restore_is_retried_by_the_next_dirty_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];

    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert!(
        world.borrow().frames.get(&WindowId(2)).is_none_or(
            |frame| !spool_domain::frame_is_visible(
                *frame,
                &[host.target_display().unwrap().visible_frame]
            )
        ),
        "the refused restore leaves the window outside the visible area"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the refused restore retains the recorded offscreen park effect"
    );
    assert!(!host.engine.is_maximizing());

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_tick();

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(WindowId(2))
        .map(|(node_id, _)| node_id)
        .unwrap();
    let expected = tree.compute_layout(display)[&node];
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        Some(&expected),
        "the next dirty reconcile retries the chain target instead of keeping the park"
    );
    assert!(
        world.borrow().frames[&WindowId(2)].origin.y < parked.origin.y,
        "the retry writes a visible chain frame, not the old offscreen frame"
    );
    assert!(!host.engine.parks_real_window(WindowId(2)));
    assert_eq!(host.rescue(), RescueOutcome::new(2, 2, 0, 0));
}

#[test]
fn display_change_ends_maximize_in_every_space_not_only_the_current_one() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 900.0, 700.0));
    }
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "the fixture parks Space 7 before switching away"
    );

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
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
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();

    // A topology change while nothing is maximizing leaves no lifecycle work
    // behind: there is no Maximize of that moment for the exit to end.
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(host.engine.maximizing_spaces().is_empty());

    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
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
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "a display change that predates the Maximize must not end it"
    );
}

#[test]
fn display_change_exit_does_not_touch_a_maximize_entered_after_it() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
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
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "the topology exit ends the Maximize that existed at trigger time"
    );

    // The user presses Maximize again after the change. This state was never
    // part of the trigger snapshot, so later ticks must leave it alone.
    host.engine.set_focused_window(Some(WindowId(1)));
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
        host.engine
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
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));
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
    assert!(!host.engine.is_maximizing());
}
