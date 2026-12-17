//! Entering Maximize: hotkey, press routing, target kinds and tween exemptions.

use super::super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;
#[test]
fn maximize_hotkey_is_consumed_for_a_managed_focus_and_passed_through_otherwise() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert!(host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(host.focused_window_is_managed());

    world.borrow_mut().focused_window = Some(WindowId(99));

    host.note_focus_event(Some(WindowId(99)));
    assert!(!host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(!host.focused_window_is_managed());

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
    // Monocle is on now: the chord stays consumed even when the front
    // application has no managed window, because that press is how the user
    // turns the mode off again.
    let space = host.spaces.current_space().expect("a current Space");
    assert!(host.spaces.is_monocle_in_space(space));
    world.borrow_mut().focused_window = Some(WindowId(99));
    world.borrow_mut().focused_now = Some(WindowId(99));
    host.on_system_event(spool_domain::SystemEvent::FocusChanged(Some(WindowId(99))));
    assert!(host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert_eq!(
        host.spaces
            .maximize_for_space(space)
            .map(|state| state.target),
        Some(LogicalWindowId(1)),
        "an unreadable focus fact freezes the target"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        },
        "the press that keeps the chord is the toggle-off"
    );
    assert!(!host.spaces.is_monocle_in_space(space));
    assert!(!host.spaces.is_maximizing());
    assert!(
        host.hotkey_should_consume(spool_domain::HotkeyAction::Reconcile),
        "only Maximize has a conditional consumption contract"
    );
}

#[test]
fn maximize_press_follows_focus_to_another_window_and_replaces_the_old_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let display = host.target_display().unwrap().visible_frame;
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
    assert_eq!(host.spaces.maximize_target(), Some(LogicalWindowId(1)));
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    // The user activates a different tiled window. The focus event itself
    // hands the maximize frame over: no second press is involved.
    world.borrow_mut().focused_window = Some(WindowId(2));
    world.borrow_mut().focused_now = Some(WindowId(2));
    host.on_system_event(spool_domain::SystemEvent::FocusChanged(Some(WindowId(2))));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(LogicalWindowId(2)),
        "the focus event hands the maximize frame to the newly focused window"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(2)), Some(&display));
    let previous_frame = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(previous_frame, &[display]),
        "the previous target is parked behind the new one: {previous_frame:?}"
    );

    // Pressing again on the new target is the plain toggle-off, and the
    // previous target comes back to its chain frame.
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(host.spaces.maximize_target(), None);
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    for window_id in [WindowId(1), WindowId(2)] {
        let node_id = tree
            .find_leaf(legacy_surface_to_logical(window_id))
            .map(|(node_id, _)| node_id)
            .expect("the toggled windows stay in the chain");
        assert_eq!(
            world.borrow().frames.get(&window_id),
            layouts.get(&node_id),
            "{window_id:?} returns to its chain frame"
        );
    }
}

#[test]
fn maximize_press_with_an_auxiliary_window_focused_still_exits() {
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

    let sheet_id = WindowId(31);
    let sheet_frame = Rect::new(260.0, 300.0, 420.0, 220.0);
    let mut sheet = live_window(sheet_id);
    sheet.frame = Some(sheet_frame);
    sheet.subrole = Some(["AX", "Sheet"].concat());
    world.borrow_mut().windows.push(sheet);
    world.borrow_mut().spaces.insert(sheet_id, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(sheet_id, sheet_frame);
    host.on_window_fact(WindowFactChange::Appeared(sheet_id));
    host.on_tick();
    world.borrow_mut().focused_window = Some(sheet_id);

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        },
        "an auxiliary sheet that briefly owns focus must not replace the Maximize target"
    );
    assert_eq!(host.spaces.maximize_target(), None);
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "the sheet keeps the frame the user put it in"
    );
}

#[test]
fn maximize_entry_parks_other_windows_interactively_and_exit_rebuilds_them() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let chain_before = layout_truth_snapshot(&host);
    let writes_before = world.borrow().writes;
    let interactive_before = world.borrow().interactive_writes;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(display),
            is_full_screen: true,
        },
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the focused window owns the visible frame"
    );
    assert!(
        world.borrow().interactive_writes > interactive_before,
        "maximize writes must use the interactive, no-readback path"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "maximize must not run the settled readback layout"
    );
    assert_eq!(host.spaces.maximize_target(), Some(LogicalWindowId(1)));
    assert_eq!(host.focus_owner(), FocusOwner::Tiling(LogicalWindowId(1)));
    let surfaces = last_backdrop_surfaces(&world);
    let maximized_surface = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Maximized)
        .expect("maximize presents its state surface");
    assert_eq!(
        maximized_surface.key,
        BackdropSurfaceKey::Window(LogicalWindowId(1))
    );
    assert_eq!(
        maximized_surface.rect, display,
        "the maximized surface follows the applied visible frame"
    );
    assert_eq!(
        surfaces.len(),
        1,
        "parked windows must not keep a padding-band surface while maximizing"
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(host.spaces.maximize_target(), None);
    assert_eq!(layout_truth_snapshot(&host), chain_before);
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "leaving maximize clears its surface"
    );
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            let frames = world.borrow();
            let surface = legacy_logical_to_surface(window);
            let row = frames.frames.get(&surface).copied();
            assert_eq!(row, Some(frame), "exit rebuilds {window:?}");
        }
    }
    assert!(
        world.borrow().frames.contains_key(&WindowId(2)),
        "the parked window is pulled back into a real frame"
    );
}

/// Maximize leaves a ring so the `maximized` border, now a BelowNormal
/// Underlay layer, is not fully covered by the real window (ADR-0038 §6).
#[test]
fn maximize_insets_the_window_by_the_space_padding_ring_and_keeps_its_border_layer_visible() {
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let target = spool_domain::maximize_target_rect(display, 6.0);
    let return_frame = world
        .borrow()
        .frames
        .get(&WindowId(1))
        .copied()
        .expect("the target starts with a frame");

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    settle_frame_animations(&mut host);
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&target),
        "the real window is inset by the ring"
    );
    assert_ne!(
        target.size, display.size,
        "the ring is a real user-visible change, not a no-op"
    );
    let surfaces = last_backdrop_surfaces(&world);
    let border = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Maximized)
        .expect("maximize presents its border surface");
    assert_eq!(
        border.rect, display,
        "the border layer is the window frame expanded by the ring"
    );
    assert!(
        border.rect.contains_rect(target),
        "the border layer contains the real window frame"
    );
    assert!(
        border.rect.size.width > target.size.width && border.rect.size.height > target.size.height,
        "the real window must not fully cover its border layer: \
         border={:?} window={target:?}",
        border.rect
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    settle_frame_animations(&mut host);
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&return_frame),
        "exit restores the pre-maximize frame"
    );
}

/// A Space in Maximize covers its own container geometry: the tiled Split
/// Handles and the Slot Drag Handle would draw container rectangles the
/// maximized window no longer shows. The handles are Floating
/// overlay layers, so leaving them in place paints them on top of the
/// maximized window (ADR-0023, ADR-0029).
#[test]
fn maximize_clears_tiled_split_and_slot_controls_and_exit_restores_them() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.present_current_interaction();

    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "the tiled Space presents Split Handles before Maximize"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "the focused tiled Slot presents its Slot Drag Handle before Maximize"
    );

    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();

    let display = host.target_display().unwrap().visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(display),
            is_full_screen: true,
        },
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "entering Maximize must retract the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        interaction
            .calls
            .borrow()
            .iter()
            .filter(|(space, _)| *space == SpaceId(7))
            .all(|(_, count)| *count == 0),
        "no Split Handle placement is presented while maximizing: {:?}",
        interaction.calls.borrow()
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "no Slot Drag Handle is presented while maximizing: {:?}",
        interaction.events.borrow()
    );
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state == BackdropState::Maximized),
        "only the maximized surface is presented while maximizing: {surfaces:?}"
    );

    // The next reconcile derives the same retracted presentation from the
    // still-tiled spine tree; it must not bring the handles back.
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();
    host.present_visible_space_handles(&[(SpaceId(7), host.target_display().unwrap())]);
    host.present_current_interaction();
    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "a reconcile pass must not re-present the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "a reconcile pass must not re-present the Slot Drag Handle: {:?}",
        interaction.events.borrow()
    );

    // Exit rebuilds the layout, so the handles come back exactly once from the
    // current chain and profile.
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "exit restores the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| { event.starts_with("slot-handle:7:") || event == "slot-handle-hide:7" })
            || interaction
                .calls
                .borrow()
                .iter()
                .any(|(space, _)| *space == SpaceId(7)),
        "exit presents the restored tiled controls for the exited Space"
    );
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "exit clears the maximized surface: {surfaces:?}"
    );
}

#[test]
fn monocle_maximizes_a_floating_standard_target_and_hands_between_layers() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(3));
    host.spaces.focus_floating_window(LogicalWindowId(3));
    let float_frame = Rect::new(300.0, 200.0, 400.0, 300.0);
    world.borrow_mut().frames.insert(WindowId(3), float_frame);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(3))
        .unwrap()
        .frame = Some(float_frame);
    let layer_before = current_view(&host.spaces).floating_layer().clone();
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.note_focus_event(Some(WindowId(3)));
    let display = host.target_display().unwrap().visible_frame;
    let space = host.spaces.current_space().expect("a current Space");

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.spaces.is_monocle_in_space(space),
        "the press puts the Space in Monocle"
    );
    assert_eq!(
        host.spaces.maximize_target(),
        Some(LogicalWindowId(3)),
        "a floating standard window is a Monocle target"
    );
    assert_eq!(
        host.spaces
            .maximize_for_space(space)
            .map(|state| state.layer),
        Some(spool_domain::MaximizeLayer::Floating)
    );
    assert_eq!(world.borrow().frames.get(&WindowId(3)), Some(&display));

    // The focus moves to a tiled window: Monocle hands the frame over without
    // moving the Floating Layer membership.
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.on_system_event(spool_domain::SystemEvent::FocusChanged(Some(WindowId(1))));
    assert_eq!(host.spaces.maximize_target(), Some(LogicalWindowId(1)));
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    // The focus returns to the floating window: it becomes the target again.
    world.borrow_mut().focused_window = Some(WindowId(3));
    world.borrow_mut().focused_now = Some(WindowId(3));
    host.on_system_event(spool_domain::SystemEvent::FocusChanged(Some(WindowId(3))));
    assert_eq!(host.spaces.maximize_target(), Some(LogicalWindowId(3)));
    assert!(host.spaces.is_monocle_in_space(space));
    assert_eq!(world.borrow().frames.get(&WindowId(3)), Some(&display));
    assert_eq!(current_view(&host.spaces).floating_layer(), &layer_before);

    // Leaving the mode restores the floating frame and keeps the layer.
    host.execute(EngineCommand::Maximize);
    assert_eq!(
        world.borrow().frames.get(&WindowId(3)),
        Some(&float_frame),
        "exit returns the floating target to its own frame"
    );
    assert_eq!(current_view(&host.spaces).floating_layer(), &layer_before);
}

/// Item #167: a proxied target's Maximize entry enlarges the *cover*; the real
/// window is written at that timeline's endpoint, the same tick the cover lands.
#[test]
fn maximize_proxy_target_reveals_writes_then_dismisses_on_the_next_frame() {
    let (mut host, world, events) = {
        let world = TestWorld {
            live_focus_reads: 0,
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
            display_refresh_rate_hz: None,
            window_server_unreadable: BTreeSet::new(),
            window_server_dead: BTreeSet::new(),
            write_axes: Vec::new(),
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
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));
    let baseline = events.borrow().len();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    assert!(
        !frame_events.iter().any(|event| event == "raise:1"),
        "nothing raises the real window over its cover: {frame_events:?}"
    );
    assert!(
        !frame_events.iter().any(|event| event == "write:1"),
        "the entry pass writes no real frame: the cover flies first: {frame_events:?}"
    );
    assert!(
        !frame_events.iter().any(|event| event == "dismiss:1"),
        "the stand-in carries the enlarge and stays until its endpoint: {frame_events:?}"
    );
    // The cover is on the engine timeline, from its proxy face to the
    // Maximize frame: the visible motion is the cover's, not the window's.
    let cover_animation = host
        .stand_in_frame_animation(LogicalWindowId(1))
        .expect("the cover owns the enlarge timeline");
    assert_eq!(cover_animation.target_frame(), display);
    assert_ne!(cover_animation.origin_frame(), display);

    // The cover's timeline endpoint writes the real window and drops the cover.
    settle_frame_animations(&mut host);
    let later = events.borrow().to_vec();
    let write = later
        .iter()
        .position(|event| event == "write:1")
        .expect("the endpoint writes the real target frame");
    let dismiss = later
        .iter()
        .position(|event| event == "dismiss:1")
        .expect("the endpoint dismisses the stand-in");
    assert!(
        write < dismiss,
        "the dismiss follows the accepted write: {later:?}"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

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

/// A stand-in covers a proxied window. On Maximize entry the cover carries the
/// enlarge, and its endpoint hands the identity over. That endpoint must not
/// wait for another Maximize layout pass or a reconcile: an unreadable AX
/// snapshot must not leave the stand-in sitting on its target with the real
/// window still parked behind it (Item #167).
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
        host.spaces.parks_real_window(LogicalWindowId(1)),
        "the focused window starts in stand-in state"
    );
    events.borrow_mut().clear();

    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    // A target its own limits cannot fit stays instant (ADR-0044 §5), so the
    // real window takes the visible frame at once and only the cover waits for
    // the loop's live-fact settlement.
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
    let presented = standins.presented.borrow();
    assert!(
        !presented.contains_key(&LogicalWindowId(1)),
        "the stand-in is gone"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the real window stays maximized"
    );
}

#[test]
fn maximize_proxy_target_keeps_the_standin_when_the_frame_write_is_refused() {
    let (mut host, world, events) = {
        let world = TestWorld {
            live_focus_reads: 0,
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
            display_refresh_rate_hz: None,
            window_server_unreadable: BTreeSet::new(),
            window_server_dead: BTreeSet::new(),
            write_axes: Vec::new(),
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
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    let baseline = events.borrow().len();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    assert!(
        !frame_events.iter().any(|event| event == "raise:1"),
        "nothing raises the real window over its cover: {frame_events:?}"
    );
    // The cover flies first; its endpoint write is the one that gets refused.
    settle_frame_animations(&mut host);
    let later = events.borrow().to_vec();
    assert!(
        !later.iter().any(|event| event == "dismiss:1"),
        "a refused endpoint landing must keep the cover: {later:?}"
    );
    assert!(
        !later.iter().any(|event| event == "dismiss:1"),
        "the refused landing leaves the cover in place: {later:?}"
    );
}
