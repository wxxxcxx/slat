use super::*;

#[test]
fn maximize_hotkey_is_consumed_for_a_managed_focus_and_passed_through_otherwise() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert!(host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(host.focused_window_is_managed());

    world.borrow_mut().focused_window = Some(WindowId(99));
    assert!(!host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(!host.focused_window_is_managed());

    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    world.borrow_mut().focused_window = Some(WindowId(99));
    assert!(
        !host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize),
        "an unmanaged front application keeps Alt+Enter while Maximize is active"
    );
    assert!(host.spaces.is_maximizing());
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
    host.spaces.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(host.spaces.maximize_target(), Some(WindowId(1)));
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    // The user activates a different managed window without leaving Maximize.
    // The press must act on that window, not on the recorded target.
    world.borrow_mut().focused_window = Some(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        },
        "one press maximizes the newly focused window instead of exiting the old one"
    );
    assert_eq!(host.spaces.maximize_target(), Some(WindowId(2)));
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
            .find_leaf(window_id)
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
    host.spaces.set_focused_window(Some(WindowId(1)));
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
    host.spaces.set_focused_window(Some(WindowId(1)));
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
    assert_eq!(host.spaces.maximize_target(), Some(WindowId(1)));
    assert_eq!(host.spaces.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    let surfaces = last_backdrop_surfaces(&world);
    let maximized_surface = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Maximized)
        .expect("maximize presents its state surface");
    assert_eq!(
        maximized_surface.key,
        BackdropSurfaceKey::Window(WindowId(1))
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
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "exit rebuilds window {window:?} from the current chain"
            );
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
    host.spaces.set_focused_window(Some(WindowId(1)));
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
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&return_frame),
        "exit restores the pre-maximize frame"
    );
}

/// A Space in Maximize covers its own container geometry: the tiled Split
/// Handles, the Slot Drag Handle and the focus band would all draw container
/// rectangles the maximized window no longer shows. The handles are Floating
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
    host.spaces.set_focused_window(Some(WindowId(1)));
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

/// The tween-capable configuration: a Maximize press ticks the target with the
/// application's own animation, so its write arms the bounded 400 ms
/// compositor-check exemption while the parked neighbours keep the instant
/// burst (an EUI-suppressing park must not tween).
#[test]
fn maximize_entry_arms_the_tween_exemption_for_the_target_only() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran,
        "the pre-maximize geometry settles so the target has a remembered frame"
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the animated maximize write armed an echo round");
    assert!(
        target_echo.exempt_tween,
        "the maximized target keeps the tween exemption"
    );
    let remaining = target_echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the tween's measured bound: {remaining:?}"
    );
    let neighbour_echo = host
        .echo_ledger
        .round_state(WindowId(2))
        .expect("the parked neighbour armed its own echo round");
    assert!(
        !neighbour_echo.exempt_tween,
        "a parked neighbour keeps the instant burst, never the tween exemption"
    );
}

/// Exiting Maximize restores the same windows: the target tweens back to its
/// return frame and arms the exemption again, so the exit's own bounds read and
/// the next reconcile judge the settled frame rather than a mid-flight one.
#[test]
fn maximize_exit_arms_the_tween_exemption_for_the_restored_target() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the animated exit write armed an echo round");
    assert!(
        target_echo.exempt_tween,
        "the restored target keeps the tween exemption"
    );
    let remaining = target_echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the tween's measured bound: {remaining:?}"
    );
}

/// With `layoutTransitionAnimation = false` the Maximize passes stay on the
/// instant baseline: the target arms the landing burst, not the tween
/// exemption, and no animated write reaches the writer.
#[test]
fn maximize_arms_the_burst_not_the_tween_exemption_when_animation_is_disabled() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the instant maximize write armed an echo round");
    assert!(
        !target_echo.exempt_tween,
        "the disabled configuration writes instantly"
    );
    assert!(
        target_echo.suppress_until <= Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
        "the instant path arms the short landing burst, not the 400 ms tween"
    );
}

/// A two-window Engine Host with both animation switches on (the product
/// defaults) and no Space padding, so the Maximize target lands exactly on the
/// display's visible frame.
fn animated_maximize_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_config(
        LayoutConfig {
            layout_transition_animation: true,
            layout_transition_duration_ms: 300,
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    )
}
