//! Toggling between tiled and floating, chain geometry and restored floats.

use super::super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use slat_platform_api::legacy::LogicalWindowId;

/// Item #131 Fix C's scope: a floating member's removal reflows nothing —
/// the chain keeps its shape — so the pass neither defers the fill nor
/// leaves a mark. The Background origin's instant semantics stay intact.
#[test]
fn a_floating_removal_in_a_background_pass_defers_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(1));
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
    let view = current_view(&host.spaces);
    let layouts = view.spine_tree().compute_layout(display);
    for (slot, window_id) in view.window_chain().window_ids().into_iter().enumerate() {
        let frame = host
            .desktop
            .live_window(legacy_logical_to_surface(window_id))
            .expect("scripted desktop reads succeed")
            .expect("window remains live")
            .frame
            .expect("fixture windows have frames");
        assert_eq!(
            frame,
            layouts[&slat_platform_api::legacy::spine_leaf_id(slot)],
            "{window_id:?} must accept its recomputed chain-slot geometry"
        );
    }
}

#[test]
fn toggling_a_tiled_window_to_floating_reflows_the_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.note_focus_event(Some(WindowId(2)));
    scripted_focus(&desktop, Some(WindowId(2)));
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
    let view = current_view(&host.spaces);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(3), LogicalWindowId(4)]
    );
    assert_eq!(view.window_chain().position(LogicalWindowId(3)), Some(1));
    assert_eq!(view.window_chain().position(LogicalWindowId(4)), Some(2));
    assert!(view.floating_layer().contains(LogicalWindowId(2)));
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
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.note_focus_event(Some(WindowId(3)));
    scripted_focus(&desktop, Some(WindowId(3)));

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
    let view = current_view(&host.spaces);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(2),
            LogicalWindowId(3),
            LogicalWindowId(4)
        ]
    );
    assert_eq!(view.window_chain().position(LogicalWindowId(3)), Some(2));
    assert_chain_geometry_matches_slots(&host);

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    host.spaces
        .remove_from_space(SpaceId(1), LogicalWindowId(1));
    host.spaces
        .remove_from_space(SpaceId(1), LogicalWindowId(2));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.spaces);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(4), LogicalWindowId(3)],
        "a departure slot past the shortened chain appends at the tail"
    );
    assert_eq!(view.window_chain().position(LogicalWindowId(3)), Some(1));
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
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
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

    host.spaces.add_floating_window(LogicalWindowId(45));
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
            live_focus_reads: 0,
            windows: vec![live_window(first)],
            window_limits_availability:
                slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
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
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    standins.clone().into(),
                    Box::new(DualPresentation::new(
                        Box::new(TestBackdrop(state.clone())),
                        Box::new(TestInteraction),
                    )),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, standins)
    };

    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert!(host.spaces.parks_real_window(LogicalWindowId(1)));
    // A command resolves its source from the system focus, never from a
    // stored owner. Model the live fact the fixture expects.
    host.desktop.0.borrow_mut().focused_window = Some(WindowId(1));
    host.desktop.0.borrow_mut().focused_now = Some(WindowId(1));

    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert!(!host.spaces.parks_real_window(LogicalWindowId(1)));
    // Proxy release animates the stand-in to the real window's size, then
    // unparks directly beneath the stand-in and fades it out on landing.
    settle_frame_animations(&mut host);
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "unpark:1"),
        "restoring a parked window to floating emits Unpark so EUI is suppressed"
    );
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
    host.spaces.add_floating_window(LogicalWindowId(2));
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
fn externally_moved_user_floating_container_stays_floating_in_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "StandardWindow"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.add_floating_window(LogicalWindowId(9));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    let _ = host.request_reconcile();

    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(LogicalWindowId(9))
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert!(
        !current_view(&host.spaces)
            .floating_layer()
            .contains(LogicalWindowId(9))
    );
}

/// RM-RECON-001, second admission path: a window that leaves the current
/// Space is re-inserted into the target Space's membership. A readable read
/// that says it cannot tile must send it to that Space's Floating Layer, not
/// its Window Chain.
///
/// Inserting it into the chain would grow the target chain by a Slot that a
/// later classification demotes, so the chain length would change twice for a
/// window that was never eligible. This is the release-build analogue of the
/// probe seed's boot-time defect.
#[test]
fn a_non_resizable_window_moving_to_another_space_joins_its_floating_layer() {
    let moved = WindowId(9);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(moved));
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(7)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(moved)),
        Some(SpaceId(7))
    );
    assert!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .contains(legacy_surface_to_logical(moved)),
        "the fixture starts as a chain member"
    );

    // The window leaves for Space 8 and reports that it cannot be resized.
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == moved)
        .unwrap()
        .is_resizable = false;

    let _ = host.request_reconcile();

    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(moved)),
        Some(SpaceId(8))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(legacy_surface_to_logical(moved)),
        "a non-resizable window joins the target's Floating Layer"
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty(),
        "it earns no Window Chain slot in the target Space"
    );
    assert_eq!(
        host.spaces
            .slot_profile_for_space(SpaceId(8))
            .unwrap()
            .ratios()
            .len(),
        0,
        "the target chain never grows a ratio for the moved window"
    );
}

#[test]
fn a_user_toggle_adopts_a_rule_ignored_window_as_floating() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));

    // The user focuses the ignored window and presses the toggle chord.
    desktop.state().borrow_mut().focused = Some(scripted_window(2));
    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        None,
        "the user's toggle clears the rule override"
    );
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );

    // A later reconcile keeps the user's choice and does not replay the rule.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}
