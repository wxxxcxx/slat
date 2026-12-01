use super::*;

#[test]
fn visible_handle_sync_updates_every_visible_space_without_running_layout() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
        (WindowId(44), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    calls.borrow_mut().clear();
    retained.borrow_mut().clear();

    host.sync_visible_spaces(false);

    assert!(
        calls.borrow().contains(&(SpaceId(1), 1)),
        "the left Visible Space must publish its one split handle: {:?}",
        calls.borrow()
    );
    assert!(
        calls.borrow().contains(&(SpaceId(2), 1)),
        "the right Visible Space must publish independently: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(1), SpaceId(2)]))
    );
}

#[test]
fn visible_handle_sync_clears_a_visible_space_without_tiled_boundaries() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    calls.borrow_mut().clear();

    host.sync_visible_spaces(false);

    assert!(
        calls.borrow().contains(&(SpaceId(2), 0)),
        "an empty or non-tiled Visible Space must explicitly clear its handle set: {:?}",
        calls.borrow()
    );
}

#[test]
fn explicit_space_switch_keeps_the_departed_space_handles_resident() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(7)]),
        (WindowId(43), vec![SpaceId(7)]),
        (WindowId(42), vec![SpaceId(8)]),
        (WindowId(44), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    calls.borrow_mut().clear();
    retained.borrow_mut().clear();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert!(
        calls.borrow().contains(&(SpaceId(8), 1)),
        "the target Space must immediately publish its handles: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(7), SpaceId(8)])),
        "leaving Space 7 must not destroy its resident handles"
    );
    let space_seven_profile = host
        .engine
        .slot_profile_for_space(SpaceId(7))
        .unwrap()
        .clone();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert!(
        calls.borrow().contains(&(SpaceId(7), 1)),
        "returning to Space 7 must publish its original handle set: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(7), SpaceId(8)])),
        "returning to Space 7 still keeps both Known Spaces' resident handles"
    );
    assert_eq!(
        host.engine.slot_profile_for_space(SpaceId(7)).unwrap(),
        &space_seven_profile,
        "switching away and back must preserve Space 7's Slot Profile"
    );
}

#[test]
fn a_space_switch_preserves_each_spaces_stand_ins_for_reuse() {
    let first = WindowId(1);
    let second = WindowId(2);
    let world = TestWorld {
        windows: vec![live_window(first), live_window(second)],
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        limits: HashMap::from([
            (
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (
                second,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([(first, vec![SpaceId(7)]), (second, vec![SpaceId(8)])]),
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
    let mut host = EngineHost::new(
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
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );

    host.start();
    state.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    state.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "Space switches must reuse stand-ins instead of dismiss/recreate: {:?}",
        events.borrow()
    );
}
