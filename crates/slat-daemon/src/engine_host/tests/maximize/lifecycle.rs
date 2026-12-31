//! Maximize across close, hide, graceful restore and daemon restart.

use super::super::*;
use crate::test_support_ids::legacy_logical_to_surface;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn closing_the_maximized_target_restores_parked_neighbours_and_chain_focus() {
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(host.spaces.maximize_target(), None);
    assert_eq!(host.focus_owner(), FocusOwner::Tiling(LogicalWindowId(2)));
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "closing the maximized target clears its surface"
    );
    let expected = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1_000.0, 750.0));
    let node = current_view(&host.spaces)
        .spine_tree()
        .find_leaf(LogicalWindowId(2))
        .map(|(node_id, _)| node_id)
        .expect("Window 2 remains in the chain");
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        expected.get(&node),
        "the parked neighbour returns to its rebuilt chain slot"
    );
    assert!(
        !host.spaces.parks_real_window(LogicalWindowId(2)),
        "closing the target leaves no residual offscreen effect for the neighbour"
    );
    assert!(
        slat_platform_api::legacy::frame_is_visible(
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
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(host.graceful_restore(), 0);
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[display]
        ),
        "shutdown must pull Maximize's temporarily parked neighbour back on screen: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn daemon_restart_does_not_reuse_maximize_state_and_startup_lays_out_all_windows() {
    let world = Rc::new(RefCell::new(TestWorld {
        live_focus_reads: 0,
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        window_limits_availability: slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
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
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::<StandInHost>::new(
                    TestStandIns::default().into(),
                    Box::new(DualPresentation::new(
                        Box::new(TestBackdrop(world.clone())),
                        Box::new(TestInteraction),
                    )),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        )
    };

    {
        let mut before = make_host();
        before.start();
        world.borrow_mut().focused_window = Some(WindowId(1));
        before.note_focus_event(Some(WindowId(1)));
        assert_eq!(
            before.execute(EngineCommand::Maximize),
            EngineCommandResult::Maximized {
                outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
            }
        );
    }

    world.borrow_mut().focused_window = None;

    let mut after = make_host();
    after.start();
    assert!(after.spaces.maximize_target().is_none());
    assert!(!after.spaces.is_maximizing());
    let display = after.target_display().unwrap().visible_frame;
    let layouts = current_view(&after.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&after.spaces).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world
                    .borrow()
                    .frames
                    .get(&legacy_logical_to_surface(window)),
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
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];

    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    assert!(
        world.borrow().frames.get(&WindowId(2)).is_none_or(|frame| {
            !slat_platform_api::legacy::frame_is_visible(
                *frame,
                &[host.target_display().unwrap().visible_frame],
            )
        }),
        "the refused restore leaves the window outside the visible area"
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(2)),
        "the refused restore retains the recorded offscreen park effect"
    );
    assert!(!host.spaces.is_maximizing());

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_tick();

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let node = tree
        .find_leaf(LogicalWindowId(2))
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
    assert!(!host.spaces.parks_real_window(LogicalWindowId(2)));
    assert_eq!(host.rescue(), RescueOutcome::new(2, 2, 0, 0));
}

#[test]
fn returning_to_maximized_space_still_restores_its_layout_and_parked_windows() {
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));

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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[display]
        ),
        "the Space's parked neighbour is restored on explicit exit: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn hiding_the_maximized_target_restores_parked_neighbours() {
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));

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
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[display]
        ),
        "hiding the maximized app restores its parked neighbours: {:?}",
        world.borrow().frames[&WindowId(2)]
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
    host.note_focus_event(Some(WindowId(1)));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus may legitimately rest on a window shown through a stand-in"
    );

    // The user clicks the normal, visible window.
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.system_focused_managed_window(),
        Some(WindowId(2)),
        "Maximize must read the same focus fact as the backdrop"
    );
    assert!(
        world
            .borrow()
            .backdrop
            .last()
            .and_then(|entry| entry.as_ref())
            .is_some_and(|surfaces| surfaces
                .iter()
                .any(|surface| surface.state == slat_platform_api::legacy::BackdropState::Focused)),
        "the backdrop pass runs after the adopted focus and carries the focused border"
    );
}
