//! Per-window Maximize behavior: focus-response exit, freeze branches,
//! restoration order and animated enter/exit (ADR-0023 2026-12-19 Amendment).

use super::super::*;
use crate::engine_host::EngineDesktop;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

pub(super) fn press_monocle_on<D, W, G>(
    host: &mut EngineHost<D, W, G>,
    world: &Rc<RefCell<TestWorld>>,
    window: WindowId,
) where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    world.borrow_mut().focused_window = Some(window);
    host.note_focus_event(Some(window));
    world.borrow_mut().focused_window = Some(window);
    host.note_focus_event(Some(window));
    world.borrow_mut().focused_now = Some(window);
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
}

fn focus_event<D, W, G>(
    host: &mut EngineHost<D, W, G>,
    world: &Rc<RefCell<TestWorld>>,
    window: WindowId,
) where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    world.borrow_mut().focused_window = Some(window);
    world.borrow_mut().focused_now = Some(window);
    host.on_system_event(SystemEvent::FocusChanged(Some(window)));
}

#[test]
fn monocle_freezes_when_a_sheet_owns_the_focus() {
    let (mut host, world, _) = host_with_state();
    let mut sheet = live_window(WindowId(31));
    sheet.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(sheet);
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    let sheet_frame = Rect::new(200.0, 200.0, 400.0, 300.0);
    world.borrow_mut().frames.insert(WindowId(31), sheet_frame);
    world.borrow_mut().events.borrow_mut().clear();

    focus_event(&mut host, &world, WindowId(31));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "a sheet taking the focus never replaces or clears the target"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&target),
        "the maximized window is not re-laid out"
    );
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("write:")),
        "a non-standard focus produces no layout write: {:?}",
        world.borrow().events.borrow()
    );
}

#[test]
fn monocle_freezes_while_the_focus_names_another_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    // Space 8 owns window 5 without ever becoming the engine's current Space,
    // which is the case the target rule freezes on. The fake desktop must list
    // it: otherwise the live read answers "no such window" and the test would
    // only exercise the unreadable-fact arm.
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(5), Rect::new(600.0, 0.0, 300.0, 200.0));
    host.spaces.ensure_space(SpaceId(8));
    assert_eq!(
        host.spaces.reconcile_live_window_in_space(
            SpaceId(8),
            &live_window(WindowId(5)),
            Rect::default(),
            FocusOwner::None,
        ),
        Some(WindowClass::Tiled)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(5)),
        Some(SpaceId(8)),
        "the fixture knows window 5 in Space 8"
    );
    press_monocle_on(&mut host, &world, WindowId(1));
    let target_before = host.spaces.maximize_target();
    assert_eq!(target_before, Some(legacy_surface_to_logical(WindowId(1))));

    focus_event(&mut host, &world, WindowId(5));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "a focus in another Space freezes this Space's target"
    );
    assert!(host.spaces.is_maximizing());
}

#[test]
fn monocle_restores_an_unmaximizable_standard_window_without_stealing_focus() {
    let (mut host, world, _) = host_with_state();
    // An ordinary AX standard window that no Known Space manages and whose
    // live frame is unreadable: it cannot carry the maximize write.
    let mut unreadable = live_window(WindowId(77));
    unreadable.frame = None;
    world.borrow_mut().windows.push(unreadable);
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(77));
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let activated_before = world.borrow().activated.len();

    focus_event(&mut host, &world, WindowId(77));

    assert_eq!(
        host.spaces.maximize_target(),
        None,
        "a standard window without a readable frame has no target to maximize, so the active maximize is restored"
    );
    assert!(!host.spaces.is_maximizing());
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    for window_id in [WindowId(1), WindowId(2)] {
        let node = tree
            .find_leaf(legacy_surface_to_logical(window_id))
            .map(|(node_id, _)| node_id)
            .expect("both windows stay in the chain");
        assert_eq!(
            world.borrow().frames.get(&window_id),
            layouts.get(&node),
            "{window_id:?} returns to its ordinary container"
        );
    }
    assert_eq!(
        world.borrow().activated.len(),
        activated_before,
        "the focus-driven restore must not activate the window the user left: {:?}",
        world.borrow().activated
    );
}

#[test]
fn an_unreadable_focus_fact_freezes_the_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );

    world.borrow_mut().fail_focused_window = true;
    host.on_system_event(SystemEvent::FocusChanged(None));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "a focus event that names no window is not evidence of a change"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&target));
}

#[test]
fn monocle_freezes_on_an_open_panel_that_sits_in_the_floating_layer() {
    let (mut host, world, _) = host_with_state();
    // An Open panel reports the standard-window subrole but is non-standard by
    // identifier, and reconcile puts it in the Floating Layer. Classifying
    // before the layer branch is what keeps this from restoring the target.
    let mut panel = live_window(WindowId(31));
    panel.identifier = Some("open-panel".into());
    world.borrow_mut().windows.push(panel);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(31), Rect::new(200.0, 200.0, 400.0, 300.0));
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(31));
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    world.borrow_mut().events.borrow_mut().clear();

    focus_event(&mut host, &world, WindowId(31));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1))),
        "an Open panel never replaces or clears the target"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&target),
        "the maximized window is not re-laid out"
    );
    assert!(host.spaces.is_maximizing());
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("write:")),
        "an Open panel produces no layout write: {:?}",
        world.borrow().events.borrow()
    );
}

#[test]
fn monocle_freezes_on_a_readable_window_with_no_standard_subrole() {
    let (mut host, world, _) = host_with_state();
    // A readable AX window without the standard subrole is non-standard even
    // though it is not a sheet and carries no Open/Save panel identifier.
    let mut auxiliary = live_window(WindowId(32));
    auxiliary.subrole = None;
    world.borrow_mut().windows.push(auxiliary);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(32), Rect::new(300.0, 150.0, 240.0, 160.0));
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    world.borrow_mut().events.borrow_mut().clear();

    focus_event(&mut host, &world, WindowId(32));

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(WindowId(1)))
    );
    assert!(host.spaces.is_maximizing());
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&target));
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("write:")),
        "a standard-less window produces no layout write: {:?}",
        world.borrow().events.borrow()
    );
}

#[test]
fn monocle_restores_for_a_standard_window_that_cannot_take_a_write() {
    let (mut host, world, _) = host_with_state();
    // A minimized standard window has a readable frame but refuses a layout
    // write, so it is not a target even though the frame half of the check
    // passes.
    let mut minimized = live_window(WindowId(78));
    minimized.is_minimized = true;
    world.borrow_mut().windows.push(minimized);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(78), Rect::new(20.0, 20.0, 180.0, 120.0));
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(78));
    press_monocle_on(&mut host, &world, WindowId(1));
    let activated_before = world.borrow().activated.len();

    focus_event(&mut host, &world, WindowId(78));

    assert_eq!(
        host.spaces.maximize_target(),
        None,
        "a standard window that cannot take the write restores the active maximize"
    );
    assert!(!host.spaces.is_maximizing());
    assert_eq!(
        world.borrow().activated.len(),
        activated_before,
        "the focus-driven restore does not steal focus"
    );
}

/// A window that caps its own size enters Monocle at the largest frame it can
/// hold, centred on the display, instead of at a full-bleed rect the
/// application clamps back into the top-left corner.
#[test]
fn monocle_enters_a_size_limited_target_centred_on_its_largest_admissible_frame() {
    let (mut host, world, _) = host_with_state();
    let limited = WindowId(1);
    world.borrow_mut().limits.insert(
        limited,
        WindowLimits::from_sizes(
            None,
            Some(slat_platform_api::legacy::Size::new(800.0, 600.0)),
        ),
    );
    host.start();
    press_monocle_on(&mut host, &world, limited);
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.spaces.maximize_target(),
        Some(legacy_surface_to_logical(limited))
    );
    assert_eq!(
        world.borrow().frames.get(&limited),
        Some(&slat_platform_api::legacy::centered(
            slat_platform_api::legacy::Size::new(800.0, 600.0),
            display
        )),
        "the target is centred on the display at its largest admissible size"
    );
    assert_eq!(
        host.spaces
            .layout_memory_for_space(SpaceId(7))
            .and_then(|memory| memory.known_limits(legacy_surface_to_logical(limited))),
        Some(WindowLimits::from_sizes(
            None,
            Some(slat_platform_api::legacy::Size::new(800.0, 600.0))
        )),
        "the pass records the limits it read"
    );
}

/// Ticket 03 acceptance: Maximize enter and exit both fly the
/// stand-in track and land through one Unpark, with zero real-window per-frame
/// AX writes.
#[test]
fn ticket_03_monocle_enter_handoff_exit_fly_standin_and_unpark() {
    use slat_platform_api::legacy::StandInMode;
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    settle_frame_animations(&mut host);
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();
    standins.modes.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    let maximize_rect = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    assert!(
        standins
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Transition),
        "Monocle enter starts the target cover in Transition style"
    );
    assert!(
        host.stand_in_frame_animation(LogicalWindowId(1)).is_some(),
        "Monocle enter flies a stand-in frame timeline"
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.kind.is_park()),
        "real windows park behind covers on entry"
    );
    writer.writes().borrow_mut().clear();
    settle_frame_animations(&mut host);
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| { write.window_id == WindowId(1) && write.kind.is_unpark() }),
        "Monocle entry lands the real target through one Unpark"
    );
    assert_eq!(desktop_state.borrow().windows[0].frame, Some(maximize_rect));

    // Exit restores the focused target through its own stand-in flight.
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    settle_frame_animations(&mut host);
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.kind.is_unpark()),
        "Monocle exit restores the target through Unpark"
    );
    assert!(host.presentation.is_idle());
    assert!(
        standins
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "Monocle flights hide only, never retire covers"
    );
}

#[test]
fn closing_the_maximized_target_restores_all_parked_windows_in_chain_order() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(3), Rect::new(500.0, 25.0, 500.0, 750.0));
    host.start();
    let display = host.target_display().unwrap().visible_frame;
    let chain_before: Vec<_> = current_view(&host.spaces).window_chain().window_ids();
    assert!(
        chain_before.len() >= 3,
        "the fixture keeps three chain windows: {chain_before:?}"
    );
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    for parked in [WindowId(2), WindowId(3)] {
        assert!(
            is_offscreen(world.borrow().frames[&parked], &[display]),
            "{parked:?} is parked during Maximize"
        );
    }

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(host.spaces.maximize_target(), None);
    let expected_order: Vec<_> = chain_before
        .into_iter()
        .filter(|window_id| *window_id != legacy_surface_to_logical(WindowId(1)))
        .collect();
    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        expected_order,
        "closing the target never reorders the surviving Window Chain"
    );
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(display);
    for window_id in [WindowId(2), WindowId(3)] {
        let node = tree
            .find_leaf(legacy_surface_to_logical(window_id))
            .map(|(node_id, _)| node_id)
            .expect("the parked neighbours stay in the chain");
        assert_eq!(
            world.borrow().frames.get(&window_id),
            layouts.get(&node),
            "{window_id:?} returns to its original chain slot"
        );
    }
}

#[test]
fn tiling_navigation_and_layout_commands_are_noops_during_maximize() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let frames_before = world.borrow().frames.clone();
    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let ratios_before = current_view(&host.spaces).slot_profile().clone();
    let focus_before = host.focus_event();

    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: slat_platform_api::legacy::FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: slat_platform_api::legacy::FocusCommand::Right,
            owner: FocusOwner::None,
            focused_window: None,
            changed: false,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Swap(
            slat_platform_api::legacy::FocusDirection::Right
        )),
        EngineCommandResult::Swapped {
            outcome: slat_platform_api::legacy::ContainerSwapOutcome::Rejected(
                slat_platform_api::legacy::ContainerSwapRejection::Busy,
            ),
        }
    );
    assert_eq!(
        host.execute(EngineCommand::InsertFocused(
            slat_platform_api::legacy::ChainEdge::First
        )),
        EngineCommandResult::Inserted {
            outcome: Err(slat_platform_api::legacy::WindowInsertError::Busy),
        }
    );
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            slat_platform_api::legacy::LayoutRatioAction::Cycle,
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Busy,
        }
    );
    assert_eq!(
        host.execute_directional_hotkey(slat_platform_api::legacy::FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::NoFocus
    );

    assert_eq!(host.spaces.maximize_target(), Some(LogicalWindowId(1)));
    assert_eq!(host.focus_event(), focus_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(current_view(&host.spaces).slot_profile(), &ratios_before);
}

/// Item #196: an animated Monocle host whose stand-in events share one ordered
/// timeline with the writer's park/unpark events.
pub(super) fn animated_monocle_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
) {
    let standins = RecordingEngineStandIns::default();
    let (host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            layout_transition_animation: true,
            layout_transition_duration_ms: 300,
            ..LayoutConfig::default()
        },
        standins.clone().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    *standins.timeline.borrow_mut() = Some(world.borrow().events.clone());
    (host, world, standins)
}

fn event_position(events: &[String], needle: &str) -> usize {
    events
        .iter()
        .position(|event| event == needle)
        .unwrap_or_else(|| panic!("missing event {needle:?}: {events:?}"))
}

#[test]
fn monocle_enter_orders_cover_then_all_parks_then_flight_then_target_unpark() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    let display = host.target_display().unwrap().visible_frame;
    // Give the neighbour a cover before entry so its dismiss must follow its
    // park write instead of exposing its real window first.
    host.standins.present(
        LogicalWindowId(2),
        Rect::new(400.0, 300.0, 300.0, 200.0),
        StandInContent::Snapshot(None),
    );
    world.borrow_mut().events.borrow_mut().clear();

    press_monocle_on(&mut host, &world, WindowId(1));

    let before_settle = world.borrow().events.borrow().clone();
    let present = event_position(&before_settle, "standin-present:1");
    let park_target = event_position(&before_settle, "park:1");
    let park_sibling = event_position(&before_settle, "park:2");
    let frame = event_position(&before_settle, "standin-frame:1");
    let frame_sibling = event_position(&before_settle, "standin-frame:2");
    assert!(
        present < park_target && present < park_sibling,
        "the target cover presents before every window parks: {before_settle:?}"
    );
    assert!(
        park_target < frame && park_sibling < frame && park_sibling < frame_sibling,
        "every park completes before the cover animations start: {before_settle:?}"
    );
    assert!(
        !before_settle.iter().any(|event| event == "unpark:1"),
        "the target does not unpark before its animation completes: {before_settle:?}"
    );

    settle_frame_animations(&mut host);

    let events = world.borrow().events.borrow().clone();
    let dismiss_sibling = event_position(&events, "standin-dismiss:2");
    assert!(
        frame_sibling < dismiss_sibling,
        "the sibling cover dismisses only after its push-out flight finishes: {events:?}"
    );
    let unpark = event_position(&events, "unpark:1");
    let dismiss = event_position(&events, "standin-dismiss:1");
    assert!(
        frame < unpark && unpark < dismiss,
        "the target unpark lands after the flight and before its cover leaves: {events:?}"
    );
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&target));
}

#[test]
fn monocle_exit_restores_siblings_only_after_target_cover_flight_ends() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    settle_frame_animations(&mut host);
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        is_offscreen(world.borrow().frames[&WindowId(2)], &[display]),
        "the sibling stays parked while Monocle is active"
    );
    world.borrow_mut().events.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    let before_settle = world.borrow().events.borrow().clone();
    let present = event_position(&before_settle, "standin-present:1");
    let park_target = event_position(&before_settle, "park:1");
    let frame = event_position(&before_settle, "standin-frame:1");
    assert!(
        present < park_target && park_target < frame,
        "the target cover presents, parks the target, then starts its flight: {before_settle:?}"
    );
    assert!(
        !before_settle.iter().any(|event| event == "unpark:1"),
        "the target does not unpark before its animation completes: {before_settle:?}"
    );
    assert!(
        !before_settle.iter().any(|event| event == "unpark:2"),
        "no sibling unparks before the target cover animation completes: {before_settle:?}"
    );
    assert!(
        is_offscreen(world.borrow().frames[&WindowId(2)], &[display]),
        "the sibling remains offscreen during the target cover flight"
    );

    settle_frame_animations(&mut host);

    let events = world.borrow().events.borrow().clone();
    let frame = event_position(&events, "standin-frame:1");
    let unpark_target = event_position(&events, "unpark:1");
    let dismiss_target = event_position(&events, "standin-dismiss:1");
    let unpark_sibling = event_position(&events, "unpark:2");
    assert!(
        frame < unpark_target && unpark_target < dismiss_target && dismiss_target < unpark_sibling,
        "phase 4 unparks the target, hides its cover, then restores the sibling: {events:?}"
    );
    assert!(
        slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[display]
        ),
        "the sibling is back on screen after the landing"
    );
}

#[test]
fn monocle_reentry_discards_an_interrupted_exit_sibling_restore() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    settle_frame_animations(&mut host);
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    // Re-enter before the exit animation lands: the new layout owns the
    // neighbour as parked, so the stale exit restore must not unpark it over
    // the new Monocle layout.
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    settle_frame_animations(&mut host);

    assert!(
        is_offscreen(world.borrow().frames[&WindowId(2)], &[display]),
        "the neighbour stays parked under the re-entered Monocle"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "unpark:2"),
        "the interrupted exit's sibling restore was discarded: {:?}",
        world.borrow().events.borrow()
    );
}

#[test]
fn monocle_cover_flight_is_owned_by_the_presentation_state_machine() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    let target = legacy_surface_to_logical(WindowId(1));
    assert!(
        host.presentation.animated_windows().contains(&target),
        "the Monocle cover flight lives in NativeAnim"
    );
    assert!(!host.presentation.is_idle());

    settle_frame_animations(&mut host);

    assert!(!host.presentation.animated_windows().contains(&target));
    assert!(
        host.presentation.is_idle(),
        "the presentation is idle once the cover flight completes"
    );
}

#[test]
fn monocle_exit_siblings_restore_inside_the_landing_drain() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    press_monocle_on(&mut host, &world, WindowId(1));
    settle_frame_animations(&mut host);
    world.borrow_mut().events.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    host.advance_frame_animations(std::time::Instant::now() + std::time::Duration::from_secs(10));
    let before_drain = world.borrow().events.borrow().clone();
    assert!(
        !before_drain
            .iter()
            .any(|event| event == "unpark:1" || event == "unpark:2"),
        "neither the target nor the sibling restores before the drain: {before_drain:?}"
    );

    host.drain_transition_completions();
    host.drain_transition_completions();

    let events = world.borrow().events.borrow().clone();
    let unpark_target = event_position(&events, "unpark:1");
    let unpark_sibling = event_position(&events, "unpark:2");
    assert!(
        unpark_target < unpark_sibling,
        "target Unpark precedes the sibling restore: {events:?}"
    );
}
