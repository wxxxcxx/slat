//! Visible-Space handle sync and stand-in carry-over across Space switches.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// Ticket 06: when the user leaves the animated Space, the transition is
/// resolved on the next reconcile tick — the handler itself does no extra
/// work, so the Space switch is not delayed. The newest target wins
/// (ADR-0032): both legs of the landing go through the off-Space locator,
/// because `AXWindows` no longer lists the leaving Space's windows. The
/// flights are seeded through the real presentation decision (the amended
/// predicate routes only limit-violating targets to the park path).
#[test]
fn a_space_switch_lands_the_leaving_transitions_on_their_newest_targets() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let mut targets = BTreeMap::new();
    for index in 0..2 {
        let window_id = WindowId(index + 1);
        let from = desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        let to = Rect::new(
            from.origin.x.max(60.0) - 60.0,
            from.origin.y,
            from.size.width,
            from.size.height,
        );
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
        targets.insert(window_id, to);
    }
    let writes_before = writer.writes().borrow().len();

    // Both windows really live on the Space about to become invisible.
    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        writer.writes().borrow().len() == writes_before,
        "the Space switch handler itself issues no write: the resolve rides the reconcile tick"
    );

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        host.presentation.is_idle(),
        "no transition outlives the visible Space: {:?}",
        host.presentation.animated_windows()
    );
    assert!(
        standins.presented_windows().is_empty(),
        "both covers leave with the landing: {:?}",
        standins.presented_windows()
    );
    let writes = writer.writes();
    let resolved = &writes.borrow()[writes_before..];
    for window_id in [WindowId(1), WindowId(2)] {
        let off_space: Vec<_> = resolved
            .iter()
            .filter(|write| {
                write.window_id == window_id && (write.kind.is_park() || write.kind.is_unpark())
            })
            .collect();
        assert_eq!(
            off_space.len(),
            1,
            "one instant Unpark landing for {window_id:?}: {resolved:?}"
        );
        assert_eq!(
            off_space.last().unwrap().frame,
            Some(targets[&window_id]),
            "the landing is the newest target, not a rollback"
        );
    }
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition landed at its newest target"
                && event.fields.get("reason").map(String::as_str) == Some("space no longer visible")
        }),
        "the chosen path is filterable in the diagnostics: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn display_change_exit_keeps_a_space_whose_display_read_failed() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));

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
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_window = Some(WindowId(3));
    world.borrow_mut().focused_now = Some(WindowId(3));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(4)));
    assert_eq!(
        host.spaces.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );

    // Both Spaces owe the topology exit, but the pass reads the display
    // inventory once per Space and the first read fails. Space 7 must stay
    // pending instead of being cleared by Space 8's success.
    host.on_system_event(SystemEvent::DisplaysChanged);
    world.borrow().fail_displays_for_reads.set(1);
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_some(),
        "a Space whose display facts were unreadable keeps its exit pending"
    );
    assert_eq!(
        host.maximize_exits
            .pending_spaces
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![SpaceId(7)],
        "the readable Space's exit is consumed and only the unreadable one stays pending"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("maximize lifecycle exit")),
        "the deferred exit is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    // Space 8's topology exit ends Maximize and restores its parked neighbour.
    assert!(!host.spaces.is_maximizing());
    assert!(host.spaces.maximize_for_space(SpaceId(8)).is_none());
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(4)],
            &[display]
        ),
        "the exited maximize restores the parked neighbour: {:?}",
        world.borrow().frames[&WindowId(4)]
    );

    // The next readable pass retries only the Space that still owes an exit.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_none(),
        "the retained Space exits once its display facts become readable"
    );
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[display]
        ),
        "the retried exit restores Space 7's parked neighbour: {:?}",
        world.borrow().frames[&WindowId(2)]
    );

    // Both exits are done: Maximize stays off and later dirty ticks never
    // revive it without a press.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(8)).is_none(),
        "once the topology exit ended Maximize, later ticks never revive it"
    );
}

/// `AXWindows` only lists the active Space's windows, so an application first
/// observed on another Space has no window notifications. A Space change must
/// ask the observer to re-enumerate the tracked applications.
#[test]
fn a_space_change_reregisters_the_observed_applications() {
    let scenario = scripted_scenario(&[1]);
    let _desktop = scenario.desktop.clone();
    let observer = scenario.observer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());

    host.on_system_event(SystemEvent::SpaceChanged);

    assert_eq!(
        observer.reregister_count(),
        1,
        "the active Space change is the moment the tracked applications' windows become enumerable"
    );
}

#[test]
fn each_display_current_visible_space_gets_a_full_layout() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert!(world.borrow().frames.contains_key(&first));
    assert!(world.borrow().frames.contains_key(&second));
    assert!(host.spaces.tree_for_space(SpaceId(1)).is_some());
    assert!(host.spaces.tree_for_space(SpaceId(2)).is_some());
}

#[test]
fn visible_space_sync_restores_handles_for_the_active_space() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert_eq!(
        calls.borrow().last().map(|(space, _)| *space),
        Some(SpaceId(1)),
        "the active display Space is displayed last after multi-display sync"
    );
}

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
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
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
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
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
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        .spaces
        .slot_profile_for_space(SpaceId(7))
        .unwrap()
        .clone();

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(7))),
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
        host.spaces.slot_profile_for_space(SpaceId(7)).unwrap(),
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
        window_limits_availability: slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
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
        fail_live_after_space_move: false,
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
        displays_reads: Cell::new(0),
        hit_test_order_reads: Cell::new(0),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        live_focus_reads: 0,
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
        display_refresh_rate_hz: None,
        window_server_unreadable: BTreeSet::new(),
        window_server_dead: BTreeSet::new(),
        write_axes: Vec::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_state_fullscreen: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        fullscreen_exits: Vec::new(),
        fullscreen_on_failed_write: None,
        reject_presses_for: None,
        closed: Vec::new(),
        frontmost_application: None,
        fail_frontmost_application: false,
        terminated_pids: Vec::new(),
        reject_terminate: false,
        events: Rc::new(RefCell::new(Vec::new())),
        ..TestWorld::default()
    };
    let state = Rc::new(RefCell::new(world));
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let _visible_history = standins.visible_windows.clone();
    let host_standins = StandInHost::from(standins)
        .with_window_reading(TestDesktop(state.clone()))
        .with_display_reading(TestDesktop(state.clone()));
    let mut host = EngineHost::new(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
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
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                host_standins,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                )),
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
    assert_eq!(
        host.standins.visible_windows(),
        &BTreeSet::from([legacy_surface_to_logical(first)]),
        "SpaceChanged updates the visible worker set synchronously before reconcile"
    );
    host.on_tick();

    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "Space switches must reuse stand-ins instead of dismiss/recreate: {:?}",
        events.borrow()
    );
}

#[test]
fn space_switch_keeps_offscreen_inactive_space_standins_and_dismisses_only_on_vanish_restore_or_tiling_off()
 {
    let first = WindowId(1);
    let second = WindowId(2);
    let world = TestWorld {
        windows: vec![live_window(first), live_window(second)],
        window_limits_availability: slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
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
        fail_live_after_space_move: false,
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
        displays_reads: Cell::new(0),
        hit_test_order_reads: Cell::new(0),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        live_focus_reads: 0,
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
        display_refresh_rate_hz: None,
        window_server_unreadable: BTreeSet::new(),
        window_server_dead: BTreeSet::new(),
        write_axes: Vec::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_state_fullscreen: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        fullscreen_exits: Vec::new(),
        fullscreen_on_failed_write: None,
        reject_presses_for: None,
        closed: Vec::new(),
        frontmost_application: None,
        fail_frontmost_application: false,
        terminated_pids: Vec::new(),
        reject_terminate: false,
        events: Rc::new(RefCell::new(Vec::new())),
        ..TestWorld::default()
    };
    let state = Rc::new(RefCell::new(world));
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let _visible_history = standins.visible_windows.clone();
    let host_standins = StandInHost::from(standins)
        .with_window_reading(TestDesktop(state.clone()))
        .with_display_reading(TestDesktop(state.clone()));
    let mut host = EngineHost::new(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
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
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                host_standins,
                Box::new(DualPresentation::new(
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                )),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );

    // Space 7 active: window 1 is on screen, window 2 is on inactive Space 8 (is_on_screen = false).
    state.borrow_mut().windows[1].window.is_on_screen = false;
    host.start();
    assert_eq!(events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        host.standins.visible_windows(),
        &BTreeSet::from([legacy_surface_to_logical(first)])
    );

    // Switch to Space 8: WindowServer clears is_on_screen on Space 7 and sets it on Space 8.
    {
        let mut world = state.borrow_mut();
        world.space = SpaceId(8);
        world.windows[0].window.is_on_screen = false;
        world.windows[1].window.is_on_screen = true;
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "inactive Space offscreen window must stay in its Space and keep its stand-in"
    );
    assert_eq!(
        host.standins.visible_windows(),
        &BTreeSet::from([legacy_surface_to_logical(second)])
    );
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(7), legacy_surface_to_logical(first))
    );

    // Switch back to Space 7: neither Space's stand-in is dismissed or recreated.
    {
        let mut world = state.borrow_mut();
        world.space = SpaceId(7);
        world.windows[0].window.is_on_screen = true;
        world.windows[1].window.is_on_screen = false;
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(events.borrow().as_slice(), &["present:1", "present:2"]);
    assert_eq!(
        host.standins.visible_windows(),
        &BTreeSet::from([legacy_surface_to_logical(first)])
    );

    // 1) Vanish real window on inactive Space 8 -> dismisses stand-in 2.
    state.borrow_mut().windows.retain(|w| w.id() != second);
    host.on_window_fact(WindowFactChange::Vanished(second));
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "retire:2"]
    );

    // 2) Restore real window 1 -> the pass flies its resident proxy toward
    // the now-fitting container (ADR-0044 §1, 2026-12-04 Amendment: the
    // stand-in start lands the real window at the endpoint) and the engine
    // timeline ends the flight, which lands the real window and dismisses
    // the cover (ADR-0046, Item #155).
    state
        .borrow_mut()
        .limits
        .insert(first, WindowLimits::unconstrained());
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    host.on_tick();
    // The cover's frame timeline needs its 220 ms of ticks; the drain below
    // emits the landing it completed and withdraws the cover.
    settle_frame_animations(&mut host);
    host.drain_transition_completions();
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "retire:2", "dismiss:1"]
    );

    // Re-enter proxy and test 3) Tiling off -> restores parked window and dismisses stand-in.
    state.borrow_mut().limits.insert(
        first,
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        events.borrow().last().map(String::as_str),
        Some("present:1")
    );
    host.execute(EngineCommand::Toggle);
    settle_frame_animations(&mut host);
    assert_eq!(
        events.borrow().last().map(String::as_str),
        Some("dismiss:1")
    );
    let restored_frame = state.borrow().frames.get(&first).copied().unwrap();
    assert!(
        restored_frame.origin.x < 100.0,
        "tiling off must restore parked window onscreen: {restored_frame:?}"
    );
}

/// Item #170 P1: the visible set unregisters a stand-in's snapshot worker for
/// every window it omits. Reading only the chain dropped the floating layer,
/// so a floating window's cover lost its capture chain on the next sync.
#[test]
fn a_floating_window_stays_visible_to_its_snapshot_worker() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(
        host.spaces.add_floating_window(LogicalWindowId(2)),
        slat_platform_api::legacy::ActiveSpaceOutcome::Applied,
        "window 2 leaves the chain for the floating layer"
    );
    assert!(
        host.spaces
            .view(SpaceId(7))
            .is_some_and(|view| view.floating_layer().contains(LogicalWindowId(2))),
        "the window really is floating"
    );

    host.sync_standin_visibility(&[(SpaceId(7), single_display_with_spaces(7, 8))]);

    let visible = host.standins.visible_windows();
    assert!(
        visible.contains(&LogicalWindowId(2)),
        "a floating window's stand-in keeps its worker: {visible:?}"
    );
    assert!(
        visible.contains(&LogicalWindowId(1)),
        "the chain is still visible"
    );
}
