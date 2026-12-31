//! Rule-driven moves and inserts into a Space or slot, and how they give up.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn a_rule_move_dismisses_a_snapshot_proxy_and_rebuilds_it_in_the_target_visible_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    // The display lists both Spaces so `index = 2` can name the target.
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("test".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Test".into(),
        is_active: true,
    }];
    host.set_rule_set(RuleSet {
        enabled: true,
        adopt_existing: true,
        rules: vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )],
    });
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the proxied window starts out covered"
    );

    // The rule dispatches to Space #8; the platform then reports it.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(1))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(1)),
        Some(SpaceId(8)),
        "engine membership commits after readback"
    );
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1"],
        "the source Space's proxy is destroyed before any rebuild"
    );

    // Make the target Space visible: the moved window is still too large for
    // its container there, so its proxy must be presented again. The platform
    // reports the new stand-in on the target Space, as a real present would.
    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.displays[0].current_space = Some(SpaceId(8));
        world
            .spaces
            .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1", "present:1"],
        "the proxy is rebuilt in the target Visible Space"
    );
}

#[test]
fn a_rule_slot_is_one_based_and_clamps_to_the_chain_tail() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Slot { index: slot(1) },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    let view = host.spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1)],
        "slot = 1 is the chain head"
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "a slot in the current Space needs no platform Space move"
    );

    // The clamp is the same action path with an ordinal past the chain end.
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Slot { index: slot(99) },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "a slot past the chain end clamps to the tail"
    );
}

#[test]
fn a_space_and_slot_rule_moves_and_inserts_in_one_atomic_action() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::SpaceAtSlot {
                target: RuleSpaceTarget::Index(2),
                slot: slot(1),
                follow: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 2);

    // The platform reports the target Space; WindowServer also clears
    // on-screen for windows it moved to a background Space. Readback is the
    // only remaining fact, so the retry must not re-run the writability gate.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(3), vec![SpaceId(2)]);
    for window in &mut desktop.state().borrow_mut().windows {
        window.window.is_on_screen = false;
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        rule_application(&host, WindowId(3)),
        Some(RuleApplication::Applied)
    );
    let tree = host
        .spaces
        .tree_for_space(SpaceId(2))
        .expect("the target Space is now known");
    assert_eq!(
        tree.all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(2)],
        "each confirmed move inserts at slot 1, so the later window is first"
    );
}

#[test]
fn a_user_move_during_a_pending_rule_move_wins_and_the_rule_gives_up() {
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
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    // The user drags the window to a Space neither the rule nor the source
    // names while the rule is waiting for readback.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::UserOverridden)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the rule never re-dispatches or pulls the window back"
    );
    assert!(rule_diagnostics(&diagnostics).is_empty());
}

#[test]
fn a_layer_switch_during_a_pending_move_wins_and_the_rule_gives_up() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert!(managed_layers(&host, WindowId(2)).0);

    // The user switches the window to floating while the rule waits for
    // readback. The container the move started from no longer exists.
    host.spaces
        .set_rule_class_override(LogicalWindowId(2), WindowClass::Floating);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::UserOverridden)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the rule neither re-dispatches nor forces the window back to tiling"
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
}

#[test]
fn a_rule_space_id_that_no_display_lists_fails_instead_of_guessing() {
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
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("does not exist")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn a_cross_display_rule_move_fails_with_the_multi_display_ticket_reference() {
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
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop.state().borrow_mut().displays.push(DisplayInfo {
        id: DisplayId("second".into()),
        frame: Rect::new(1440.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(1440.0, 25.0, 1440.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(9)),
        name: "Second".into(),
        is_active: false,
    });
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("ticket 05")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn a_deferred_window_that_becomes_writable_in_the_rule_target_space_is_applied() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let rule = window_rule(
        RuleMatch {
            app_name: Some("Scripted".into()),
            ..Default::default()
        },
        space_index_action(2),
    );
    let rule_ref = RuleRef {
        index: 0,
        name: rule.name.clone(),
        action: rule.action,
    };
    // Classify the window before the rule exists, so the deferred action has a
    // container and the setup itself never dispatches the rule's move.
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(1)), (true, false));
    host.set_rule_set(startup_rule_set(vec![rule]));

    // The rule was decided while the window waited; the origin is the Space it
    // was managed in.
    host.rule_ledgers.decisions.insert(
        LogicalWindowId(1),
        RuleDecision::Matched {
            rule: rule_ref.clone(),
            application: RuleApplication::Deferred,
            detail: None,
        },
    );
    host.remember_rule_move_origin(LogicalWindowId(1), Some(SpaceId(1)));

    // The window becomes writable already in the rule's target Space: the app
    // or the WindowServer restored it there, not this rule's dispatch.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    let displays = desktop.displays().unwrap();
    host.apply_pending_rule_move(WindowId(1), &rule_ref, &displays);

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied),
        "a window restored straight into the rule's target Space satisfies the action"
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the rule never needed to write a Space move"
    );
    assert_eq!(
        rule_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
}

fn rule_move_two_space_world(
    standins: &RecordingEngineStandIns,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("test".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Test".into(),
        is_active: true,
    }];
    (host, world, diagnostics)
}

#[test]
fn a_cross_space_move_reuses_the_presented_standin_when_direct_move_succeeds() {
    let standins = RecordingEngineStandIns::default();
    *standins.space_move_succeeds.borrow_mut() = true;
    let (mut host, world, diagnostics) = rule_move_two_space_world(&standins);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        standins.space_move_calls.borrow().as_slice(),
        &[(LogicalWindowId(1), SpaceId(8))],
        "the daemon tries the direct Space move first"
    );
    assert!(
        standins
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "a successful direct move never retires or rebuilds the stand-in"
    );
    assert_eq!(
        standins.presentations.borrow().len(),
        1,
        "the stand-in keeps its original presentation instead of rebuilding"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in moved to target Space"),
        "a direct move emits a bounded Notice"
    );
}

#[test]
fn a_cross_space_move_falls_back_to_retire_and_pending_rebuild_when_move_fails() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = rule_move_two_space_world(&standins);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        standins.space_move_calls.borrow().as_slice(),
        &[(LogicalWindowId(1), SpaceId(8))],
        "the failed direct move was attempted before falling back"
    );
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1"],
        "a failed move falls back to the retire path"
    );
    assert!(
        host.standins.presented(LogicalWindowId(1)).is_none(),
        "the fallback leaves the stand-in retired for PendingRebuild"
    );
}
