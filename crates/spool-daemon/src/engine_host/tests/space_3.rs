use super::*;

#[test]
fn space_switch_keeps_offscreen_inactive_space_standins_and_dismisses_only_on_vanish_restore_or_tiling_off()
 {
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
    let visible_history = standins.visible_windows.clone();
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

    // Space 7 active: window 1 is on screen, window 2 is on inactive Space 8 (is_on_screen = false).
    state.borrow_mut().windows[1].window.is_on_screen = false;
    host.start();
    assert_eq!(events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        visible_history.borrow().last(),
        Some(&BTreeSet::from([first]))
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
        visible_history.borrow().last(),
        Some(&BTreeSet::from([second]))
    );
    assert!(host.spaces.contains_window_in_space(SpaceId(7), first));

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
        visible_history.borrow().last(),
        Some(&BTreeSet::from([first]))
    );

    // 1) Vanish real window on inactive Space 8 -> dismisses stand-in 2.
    state.borrow_mut().windows.retain(|w| w.id() != second);
    host.on_window_fact(WindowFactChange::Vanished(second));
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "dismiss:2"]
    );

    // 2) Restore real window 1 -> the pass flies its resident proxy toward
    // the now-fitting container (ADR-0044 §1, 2026-12-04 Amendment: the
    // stand-in start lands the real window at the endpoint) and the fake
    // AppKit completes the flight at the next drain, which lands the real
    // window and dismisses the cover.
    state
        .borrow_mut()
        .limits
        .insert(first, WindowLimits::unconstrained());
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "dismiss:2", "dismiss:1"]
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

#[test]
fn unreadable_displays_hide_every_space_backdrop_without_writing() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_displays = true;
    let writes_before = world.borrow().writes;

    host.present_backdrop();

    let world = world.borrow();
    assert_eq!(
        world.backdrop.last(),
        Some(&None),
        "an unreadable display inventory must hide every retained backdrop window"
    );
    assert_eq!(world.backdrop_spaces.last(), Some(&None));
    assert_eq!(
        world.writes, writes_before,
        "presenting a backdrop must never write a real window"
    );
}

/// Repeated clicks the Space guard refuses because the hit stand-in belongs to
/// another Space are ordinary use, not failures. One pointer-Space episode
/// produces one aggregated `Notice` carrying the count; the episode ends when
/// the pointer's Space changes, so a new Space entry starts a new line.
#[test]
fn repeated_pointer_space_refusals_collapse_into_one_notice_per_space_entry() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The visible Space (#7) is not where the stand-in's window lives.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    let baseline = diagnostics.0.borrow().len();

    for _ in 0..3 {
        click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        baseline,
        "three refusals in one Space entry must not write three lines: {:?}",
        &diagnostics.0.borrow()[baseline..]
    );

    // Leaving the pointer's Space ends the episode.
    world.borrow_mut().space = SpaceId(0);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow()[baseline..].to_vec();
    let refusals = events
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        refusals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("7"),
        "the line names the Space the click happened in"
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("3"),
        "the single line carries how many refusals it absorbed"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.level == spool_domain::DiagnosticLevel::Error
                && event.message.contains("Space boundary")),
        "an expected cross-Space click is never an Error: {events:?}"
    );

    // A new Space entry starts a new episode rather than reviving the old one.
    let baseline = diagnostics.0.borrow().len();
    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let refusals = diagnostics.0.borrow()[baseline..]
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("1")
    );
}

/// A guard that cannot read the Space cannot decide the click is expected, so
/// that case stays an `Error`: it is the anomaly the aggregation must not hide.
#[test]
fn an_unreadable_pointer_space_guard_still_reports_an_error() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Error);
    assert!(
        !events
            .iter()
            .any(|event| event.message == "pointer click refused across a Space boundary"),
        "an unreadable membership is not the expected cross-Space click: {events:?}"
    );
}

/// The same rule when no Space is readable at all: still unreadable, still an
/// `Error`.
#[test]
fn an_unreadable_pointer_space_still_reports_an_error() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world, diagnostics) = host_with_stand_in_click_target_and_diagnostics(
        Rect::new(0.0, 25.0, 500.0, 750.0),
        Some(vec![display]),
    );
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Error);
}

/// RM-SPACE-002: a move to a *lower* numbered Space must read its source from
/// the moving window, not from the container id.
///
/// Tiling ContainerIDs are Spine leaf ids keyed by slot (`t:1` is slot 0), so
/// the same id exists in every Space with a window in that slot. Resolving the
/// source Space by scanning known Spaces in id order answers the lowest Space,
/// which for a high-to-low move is the target itself and reads as `Noop`.
#[test]
fn moving_a_container_to_a_lower_numbered_space_moves_instead_of_noop() {
    let (mut host, world, _) = host_with_state();
    let source_space = SpaceId(3987);
    let target_space = SpaceId(1);
    {
        let mut world = world.borrow_mut();
        world.space = target_space;
        world.spaces.insert(WindowId(1), vec![target_space]);
        world.spaces.insert(WindowId(2), vec![target_space]);
        world.displays = vec![single_display_with_spaces(target_space.0, source_space.0)];
    }
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));

    // Ascending move: Space 1 -> Space 3987 leaves one chain member in each
    // Space, so both now expose the slot-0 Spine leaf id `t:1`.
    assert_eq!(
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(source_space), false),
        spool_domain::ContainerMoveOutcome::Moved
    );

    world.borrow_mut().space = source_space;
    world.borrow_mut().displays[0].current_space = Some(source_space);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    host.spaces.set_focused_window(Some(WindowId(1)));
    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(target_space), false);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::Moved,
        "moving from Space 3987 back to Space 1 must not read as already-in-target"
    );
    let mut target_windows = host.spaces.window_ids_for_space(target_space);
    target_windows.sort_unstable();
    assert_eq!(target_windows, vec![WindowId(1), WindowId(2)]);
    assert!(
        host.spaces
            .window_ids_for_space(source_space)
            .iter()
            .all(|window_id| *window_id != WindowId(1)),
        "the moved window left Space 3987"
    );
}
