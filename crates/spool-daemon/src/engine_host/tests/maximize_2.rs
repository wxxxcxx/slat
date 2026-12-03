use super::*;

#[test]
fn maximize_floating_target_returns_to_its_frame_without_touching_layer_order_or_recency() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.spaces.add_floating_window(WindowId(3));
    host.spaces.focus_floating_window(WindowId(3));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(3), Rect::new(300.0, 200.0, 400.0, 300.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(3))
        .unwrap()
        .frame = Some(Rect::new(300.0, 200.0, 400.0, 300.0));
    let layer_before = current_view(&host.spaces).floating_layer().clone();
    world.borrow_mut().focused_window = Some(WindowId(3));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(world.borrow().frames.get(&WindowId(3)), Some(&display));
    assert_eq!(host.spaces.focus_owner(), FocusOwner::Floating(WindowId(3)));
    assert_eq!(current_view(&host.spaces).floating_layer(), &layer_before);
    assert_eq!(
        current_view(&host.spaces).user_floating(),
        &layer_before
            .order()
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(3)),
        Some(&Rect::new(300.0, 200.0, 400.0, 300.0)),
        "a normal floating target returns to its pre-maximize frame"
    );
    assert_eq!(host.spaces.focus_owner(), FocusOwner::Floating(WindowId(3)));
    assert_eq!(current_view(&host.spaces).floating_layer(), &layer_before);
}

#[test]
fn maximize_proxy_target_reveals_writes_then_dismisses_on_the_next_frame() {
    let (mut host, world, events) = {
        let world = TestWorld {
            windows: vec![live_window(WindowId(1))],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                WindowId(1),
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(WindowId(1), Rect::new(0.0, 25.0, 640.0, 480.0))]),
            spaces: HashMap::from([(WindowId(1), vec![SpaceId(7)])]),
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
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let events = standins.events.clone();
        let host = EngineHost::new(
            LayoutConfig {
                space_padding: spool_domain::LayoutPadding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                    right: 0.0,
                },
                ..LayoutConfig::default()
            },
            EngineHostDependencies {
                desktop: TestDesktop(state.clone()),
                writer: TestWriter(state.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(standins.clone()),
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, events)
    };

    world.borrow_mut().events = events.clone();
    host.start();
    assert!(host.spaces.parks_real_window(WindowId(1)));
    let baseline = events.borrow().len();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    let raise = frame_events
        .iter()
        .position(|event| event == "raise:1")
        .expect("the real target is revealed");
    let write = frame_events
        .iter()
        .position(|event| event == "write:1")
        .expect("the target frame is written");
    assert!(
        raise < write,
        "reveal precedes the frame write: {frame_events:?}"
    );
    assert!(
        !frame_events.iter().any(|event| event == "dismiss:1"),
        "the stand-in is retained until the next frame: {frame_events:?}"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    host.apply_current_layout();
    let later = events.borrow().to_vec();
    let dismiss = later
        .iter()
        .position(|event| event == "dismiss:1")
        .expect("the next frame dismisses the stand-in");
    assert!(
        write < dismiss,
        "the dismiss follows the accepted write: {later:?}"
    );

    let exit_baseline = events.borrow().len();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let exit_events = events.borrow()[exit_baseline..].to_vec();
    assert!(
        exit_events.iter().any(|event| event == "present:1"),
        "a proxy target returns to its proxy presentation: {exit_events:?}"
    );
    assert!(
        world
            .borrow()
            .frames
            .get(&WindowId(1))
            .is_some_and(|frame| { is_offscreen(*frame, &[Rect::new(0.0, 25.0, 1_000.0, 750.0)]) }),
        "the proxy's real window returns offscreen: {:?}",
        world.borrow().frames.get(&WindowId(1))
    );
}

/// A stand-in covers a proxied window. On Maximize entry the real window is
/// revealed and written, but the cover is deliberately kept for one frame. That
/// dismissal must not wait for another Maximize layout pass: a reconcile can be
/// gated by an unreadable AX snapshot for seconds, leaving the stand-in on top
/// of the maximized window.
#[test]
fn maximize_proxy_target_dismisses_its_cover_on_the_next_tick_without_a_reconcile() {
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins.clone()));
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(
        host.spaces.parks_real_window(WindowId(1)),
        "the focused window starts in stand-in state"
    );
    events.borrow_mut().clear();

    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the real window owns the visible frame"
    );
    assert!(
        !events.borrow().iter().any(|event| event == "dismiss:1"),
        "the cover stays for one frame: {:?}",
        events.borrow()
    );

    // The AX snapshot is invalid for this tick, so no reconcile can run.
    world.borrow_mut().snapshot_pending = true;
    host.on_tick();
    assert!(
        events.borrow().iter().any(|event| event == "dismiss:1"),
        "the engine loop dismisses the cover without a reconcile: {:?}",
        events.borrow()
    );
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "the stand-in is gone"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the real window stays maximized"
    );
}

/// Maximize's own writes invalidate the AX snapshot. The exit cannot wait for
/// the next generation (a full capture outlasts the command), so it resolves
/// every frame from the Window Chain and the constraints Layout Memory already
/// knows, writes them, and proves the visible ones with WindowServer bounds.
/// The parked neighbour must come back inside the same command.
#[test]
fn maximize_exit_restores_parked_neighbours_in_the_same_command_after_snapshot_invalidation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.spaces.parks_real_window(WindowId(2)),
        "the neighbour is parked"
    );

    let visible_frame = host.target_display().unwrap().visible_frame;
    let (expected_one, expected_two) = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        (
            layouts[&tree.find_leaf(WindowId(1)).unwrap().0],
            layouts[&tree.find_leaf(WindowId(2)).unwrap().0],
        )
    };

    // The Maximize writes invalidated the snapshot the exit used to wait for.
    let ensures_before = world.borrow().snapshot_ensures;
    let bounds_before = world.borrow().bounds_reads;
    let activated_before = world.borrow().activated.len();
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    world.borrow().events.borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        Some(&expected_two),
        "the parked neighbour comes back inside the exit command"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&expected_one),
        "the target returns to its slot"
    );
    assert!(
        !host.spaces.parks_real_window(WindowId(2)),
        "no neighbour is left parked"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the exit must not wait for a new AX generation"
    );
    assert!(
        world.borrow().bounds_reads > bounds_before,
        "the exit proves its writes with WindowServer bounds instead of AX"
    );
    assert!(
        !host.layout_deferred(),
        "a WindowServer-verified exit is not a deferred layout"
    );
    assert_eq!(
        world.borrow().activated.last().copied(),
        Some(WindowId(1)),
        "exit hands focus back to the window that was maximized"
    );
    assert!(
        world.borrow().activated.len() > activated_before,
        "the exit activates the restored target explicitly"
    );
}
