use super::*;

/// The exit plan must not place a window it already knows cannot fit its slot.
/// A known minimum larger than the container resolves straight to the parked
/// proxy presentation: one offscreen write behind a cover, never a visible
/// write to the slot followed by a second move.
#[test]
fn maximize_exit_parks_a_constrained_target_without_writing_the_slot_first() {
    let stand_ins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(stand_ins.clone()), Box::new(TestInteraction));
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.engine).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(WindowId(1)).unwrap().0]
    };
    let writes_before = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count();
    stand_ins.presentations.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    let parked = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the constrained target is parked offscreen: {parked:?}"
    );
    assert!(
        !spool_domain::rectangles_within_tolerance(slot, parked),
        "the target never lands in the slot it cannot fit"
    );
    let writes = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count()
        - writes_before;
    assert_eq!(
        writes, 1,
        "the exit parks the target once instead of placing it and moving it again"
    );
    let presented = stand_ins.presentations.borrow();
    assert!(
        presented
            .iter()
            .any(|(window_id, rect, _)| *window_id == WindowId(1)
                && spool_domain::rectangles_within_tolerance(slot, *rect)),
        "the cover takes the slot the real window cannot occupy"
    );
    assert!(
        host.engine.parks_real_window(WindowId(1)),
        "the parked presentation is recorded in Layout Memory"
    );
}

/// When the WindowServer readback cannot confirm a visible placement, the exit
/// keeps the honest fallback: mark the scheduler dirty and report the deferral
/// so the next reconcile retries. It is not the normal path.
#[test]
fn maximize_exit_marks_the_layout_deferred_when_windowserver_bounds_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_windows = true;
    world.borrow_mut().fail_windows_until_snapshot_ensured = true;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        host.layout_deferred(),
        "an unverified exit must report the deferral instead of claiming it landed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the unverified write"
    );
}

/// A WindowServer frame that does not match yet is not a failed exit: the
/// write was accepted and the application applies geometry asynchronously. The
/// exit schedules a retry but must not report a deferred layout.
#[test]
fn maximize_exit_retries_a_mismatched_windowserver_frame_without_reporting_deferred() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // The application ignores the requested geometry and reports a different
    // frame to the window server.
    world.borrow_mut().clamp_frames_to = Some(Rect::new(0.0, 25.0, 200.0, 200.0));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        !host.layout_deferred(),
        "an accepted write whose frame trails must not be reported as deferred"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the frame that did not land"
    );
}

/// A Maximize press right after an exit must not depend on a fresh AX focus
/// snapshot: the exit's own writes invalidate it. The engine's Focus Owner
/// still names a managed window, so the chord is consumed and the press enters.
#[test]
fn maximize_press_after_exit_uses_the_engine_focus_when_ax_focus_is_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    // The exit invalidated the AX snapshot the focus read comes from.
    world.borrow_mut().fail_focused_window = true;
    assert!(
        host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize),
        "a stale AX focus read must not hand the chord to the app"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        },
        "the engine Focus Owner still names the managed target"
    );
}

#[test]
fn maximize_proxy_target_keeps_the_standin_when_the_frame_write_is_refused() {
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
    assert!(host.engine.parks_real_window(WindowId(1)));
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    let baseline = events.borrow().len();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    let _raise = frame_events
        .iter()
        .position(|event| event == "raise:1")
        .expect("the real target is revealed even when the write will fail");
    let _write = frame_events
        .iter()
        .position(|event| event == "write:1")
        .expect("the refused frame write is observed");
    assert!(
        !frame_events.iter().any(|event| event == "dismiss:1"),
        "a refused frame write must keep the stand-in: {frame_events:?}"
    );
}

#[test]
fn maximize_refused_target_is_retried_by_the_next_dirty_reconcile_without_readback_writes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let settled_writes_before = world.borrow().writes;

    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_ne!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the refused maximize write must not be recorded as applied"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the rest of the Space still moves to its maximize parking positions"
    );
    let interactive_after_entry = world.borrow().interactive_writes;
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the failed maximize write remains on the interactive path"
    );

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the dirty reconcile retries the same idempotent maximize target"
    );
    assert!(
        world.borrow().interactive_writes > interactive_after_entry,
        "the retry uses the interactive write path"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the retry must not switch to the settled layout/readback path"
    );
}
