use super::*;

/// Item #131 Fix C's scope: a floating member's removal reflows nothing —
/// the chain keeps its shape — so the pass neither defers the fill nor
/// leaves a mark. The Background origin's instant semantics stay intact.
#[test]
fn a_floating_removal_in_a_background_pass_defers_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.add_floating_window(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(999)));
    host.on_tick();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a floating departure reflows nothing and marks nothing"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no cover for a floating departure: {:?}",
        standins.presentations.borrow()
    );
}

pub(crate) fn assert_chain_geometry_matches_slots(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) {
    let display = host
        .target_display()
        .expect("fixture has a target display")
        .visible_frame;
    let view = current_view(&host.engine);
    let layouts = view.spine_tree().compute_layout(display);
    for (slot, window_id) in view.window_chain().window_ids().into_iter().enumerate() {
        let frame = host
            .desktop
            .live_window(window_id)
            .expect("scripted desktop reads succeed")
            .expect("window remains live")
            .frame
            .expect("fixture windows have frames");
        assert_eq!(
            frame,
            layouts[&spool_domain::spine_leaf_id(slot)],
            "{window_id:?} must accept its recomputed chain-slot geometry"
        );
    }
}

#[test]
fn toggling_a_tiled_window_to_floating_reflows_the_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(2)));
    let floating_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_eq!(view.window_chain().position(WindowId(4)), Some(2));
    assert!(view.floating_layer().contains(WindowId(2)));
    assert_eq!(
        host.desktop
            .live_window(WindowId(2))
            .unwrap()
            .unwrap()
            .frame,
        Some(floating_frame),
        "the floating window keeps its current frame"
    );
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn toggling_a_floating_window_back_to_tiling_restores_its_slot_or_appends() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(3)));

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(2));
    assert_chain_geometry_matches_slots(&host);

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    host.engine.remove_from_space(SpaceId(1), WindowId(1));
    host.engine.remove_from_space(SpaceId(1), WindowId(2));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(4), WindowId(3)],
        "a departure slot past the shortened chain appends at the tail"
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn empty_and_float_only_screens_publish_no_handles() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(45)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(45), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    placements.borrow_mut().clear();

    host.engine.add_floating_window(WindowId(45));
    host.sync_visible_spaces(false);

    assert_eq!(
        latest_placements(&placements, SpaceId(2)).len(),
        0,
        "a Space with only a floating window has no adjustable Split boundary"
    );
    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);
    assert_eq!(
        latest_placements(&placements, SpaceId(3)).len(),
        0,
        "an empty Visible Space has no adjustable Split boundary"
    );
    assert_eq!(
        latest_placements(&placements, SpaceId(1)).len(),
        1,
        "the screen with two tiled windows keeps its handle"
    );
}

#[test]
fn toggling_a_parked_window_to_floating_restores_it_and_dismisses_its_standin() {
    let (mut host, world, standins) = {
        let first = WindowId(1);
        let world = TestWorld {
            windows: vec![live_window(first)],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(first, Rect::new(20.0, 20.0, 1_500.0, 1_200.0))]),
            spaces: HashMap::from([(first, vec![SpaceId(7)])]),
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
        let host = EngineHost::new(
            LayoutConfig::default(),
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
        (host, state, standins)
    };

    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert!(host.engine.parks_real_window(WindowId(1)));

    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert!(!host.engine.parks_real_window(WindowId(1)));
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let restored_frame = world.borrow().frames.get(&WindowId(1)).copied().unwrap();
    assert!(
        restored_frame.origin.x < 100.0,
        "floating toggle must restore parked window onscreen: {restored_frame:?}"
    );
}

#[test]
fn graceful_restore_includes_managed_floating_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(2));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), offscreen);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(offscreen);
        window.window.cg_bounds = Some(offscreen);
    }
    assert_eq!(host.graceful_restore(), 0);
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(2)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn directional_hotkey_moves_a_floating_window_by_the_configured_step_in_all_four_directions() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 13.5);
    let start = Rect::new(300.0, 200.0, 400.0, 300.0);

    for (direction, expected) in [
        (FocusDirection::Left, Rect::new(286.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Right, Rect::new(313.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Up, Rect::new(300.0, 186.5, 400.0, 300.0)),
        (FocusDirection::Down, Rect::new(300.0, 213.5, 400.0, 300.0)),
    ] {
        world.borrow_mut().frames.insert(id, start);
        world.borrow_mut().writes = 0;

        assert_eq!(
            host.execute_directional_hotkey(direction),
            super::super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "{direction:?}"
        );
        assert_eq!(world.borrow().writes, 1, "{direction:?}");
        assert_eq!(world.borrow().frames[&id], expected, "{direction:?}");
    }
}

#[test]
fn a_floating_directional_hotkey_does_not_inherit_a_previous_layout_deferral() {
    let (mut host, _world, _, _) = host_with_dialog();
    host.layout_deferred = true;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert!(
        !host.layout_deferred(),
        "a command that runs no layout must not report the previous deferral"
    );
}

#[test]
fn repeated_keydowns_submit_one_independent_configured_floating_step_each() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 17.0);
    let truth = layout_truth_snapshot(&host);
    let start = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    let _ = host.scheduler.take_for_tick();

    for keydown in 1..=3 {
        assert_eq!(
            host.execute_directional_hotkey(FocusDirection::Right),
            super::super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "keydown {keydown}"
        );
        assert_eq!(
            world.borrow().frames[&id],
            Rect::new(
                start.origin.x + 17.0 * keydown as f64,
                start.origin.y,
                start.size.width,
                start.size.height,
            ),
            "keydown {keydown}"
        );
        assert_eq!(layout_truth_snapshot(&host), truth, "keydown {keydown}");
    }

    assert_eq!(world.borrow().writes, 3);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "fixed-step hotkey moves must not dirty layout truth"
    );
}

#[test]
fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let moved = host
        .move_floating(FocusDirection::Right)
        .expect("a focused float accepts a move");
    assert_eq!(moved, GeometryOutcome::Applied);
    let after_move = world.borrow().frames[&id];
    assert_eq!(
        after_move.origin.x,
        before.origin.x + spool_domain::MOVE_STEP
    );
    assert_eq!(after_move.origin.y, before.origin.y);

    let resized = host
        .resize_floating(FocusDirection::Down)
        .expect("a focused float accepts a resize");
    assert_eq!(resized, GeometryOutcome::Applied);
    let after_resize = world.borrow().frames[&id];
    assert_eq!(
        after_resize.size.height,
        after_move.size.height + spool_domain::RESIZE_STEP
    );
}
