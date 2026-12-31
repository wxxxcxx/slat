//! Fullscreen Spaces: moves, the grace window and startup retries.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// §6.3 / Q11: a target display showing a native fullscreen Space refuses the
/// move with its own outcome and touches nothing. The full screen picture must
/// not gain a tiled window, and no Space, frame, focus or follow state moves.
#[test]
fn a_display_showing_a_fullscreen_space_refuses_the_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(8),
        kind: SpaceType::FullscreenApp,
    }]);
    displays[1].current_space = Some(SpaceId(8));
    world.borrow_mut().displays = displays;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let source_tree = host
        .spaces
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    let target_tree_before = host.spaces.tree_for_space(SpaceId(8));
    let writes_before = world.borrow().writes;
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let memberships_before = world.borrow().spaces.clone();
    let current_space_before = host.spaces.current_space();
    let focus_display_before = host.focus_guard.focus_display_id.clone();
    let focus_owner_before = host.focus_owner();

    for target in [
        slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
        slat_platform_api::legacy::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            slat_platform_api::legacy::ContainerMoveOutcome::TargetSpaceFullscreen
        );
    }

    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree
    );
    assert_eq!(host.spaces.tree_for_space(SpaceId(8)), target_tree_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(host.spaces.current_space(), current_space_before);
    assert_eq!(host.focus_guard.focus_display_id, focus_display_before);
    assert_eq!(host.focus_owner(), focus_owner_before);
}

#[test]
fn an_unconfirmed_fullscreen_clears_on_timeout_and_is_an_error() {
    let (mut host, _world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(LogicalWindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(LogicalWindowId(1)));
    assert!(host.control_grace().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("fullscreen")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == slat_platform_api::legacy::DiagnosticLevel::Error
        }),
        "a fullscreen no fact confirmed is an Error, unlike close or minimize"
    );
}

#[test]
fn the_is_full_screen_fact_confirms_and_clears_the_grace() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(LogicalWindowId(1)));

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            is_full_screen: true,
            ..all_controls_enabled()
        },
    );
    let reads_before = world.borrow().control_capability_reads;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the fact invalidated the capability cache and the reconcile re-read it"
    );
    assert!(
        !host.controls_are_pending_for(LogicalWindowId(1)),
        "is_full_screen is the fullscreen confirmation"
    );
    assert!(host.control_grace().is_empty());
}

#[test]
fn fullscreen_removes_the_window_and_dismisses_the_standin_then_the_exit_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(LogicalWindowId(1)));

    world.borrow_mut().windows[0].is_full_screen = true;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        !host
            .spaces
            .tiling_window_ids()
            .contains(&LogicalWindowId(1)),
        "a full-screen window is no longer layout writable"
    );
    assert!(
        !standins
            .presented
            .borrow()
            .contains_key(&LogicalWindowId(1)),
        "membership reconcile dismisses the stand-in of the full-screen window"
    );
    assert!(
        !host.controls_are_pending_for(LogicalWindowId(1)),
        "the dismissed stand-in also ends the grace period"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_full_screen = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        standins
            .presented
            .borrow()
            .contains_key(&LogicalWindowId(1)),
        "leaving full screen re-adds the window and rebuilds its stand-in"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again"
    );
}

#[test]
fn a_fullscreen_window_matches_now_and_a_class_action_applies_without_exiting_full_screen() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                fullscreen: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();

    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    let writes_before = writer.writes().borrow().len();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // Q16 and ticket 06: `ignore`/`floating` are class overrides, not window
    // writes, so they apply while the window is fullscreen. Slat never exits
    // full screen on its own to apply a rule.
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        Some(WindowClass::Floating)
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before,
        "a class override never writes the window"
    );
    assert!(
        desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|window| window.id() == WindowId(2))
            .unwrap()
            .is_full_screen,
        "Slat never leaves full screen to satisfy a rule"
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );

    // Once the user leaves full screen the recorded decision is not
    // re-evaluated; the classifier reads the override the rule wrote.
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_fullscreen_window_defers_a_space_move_until_it_is_writable() {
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
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // Q16: the window matches, but a move waits for writability. Slat never
    // exits full screen on its own and never writes a Space move. An
    // unwritable window is not classified into a Space, so the dump has no row
    // for it yet; the decision is observable through its diagnostic.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        !host
            .spaces
            .managed_window_ids()
            .contains(&LogicalWindowId(2))
    );
    assert_eq!(
        rule_diagnostics(&diagnostics)[0]
            .fields
            .get("result")
            .map(String::as_str),
        Some("deferred")
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // The writable pass dispatches exactly one move and waits for readback.
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2))
    );
}

#[test]
fn adopt_existing_true_defers_a_fullscreen_startup_window_without_exiting_it() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "Slat never exits full screen or writes the window to satisfy a rule"
    );
    assert!(
        desktop.state().borrow().windows[0].is_full_screen,
        "the rule never leaves full screen on its own"
    );

    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}

#[test]
fn a_fullscreen_startup_window_retries_after_leaving_its_fullscreen_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(3)]);
        // A real fullscreen window lives on its own fullscreen Space, which is
        // the display's current Space while it is fullscreen.
        state.displays[0].spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(3),
                kind: SpaceType::FullscreenApp,
            },
        ]);
        state.displays[0].current_space = Some(SpaceId(3));
        state.current_space = SpaceId(3);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // Leaving full screen returns the window to its user Space. That is the
    // transition the rule waited for, not a user move: the retry must land.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(1));
        state.current_space = SpaceId(1);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))],
        "the deferred action retries once the fullscreen transition lands"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(1)),
        Some(SpaceId(2))
    );
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}
