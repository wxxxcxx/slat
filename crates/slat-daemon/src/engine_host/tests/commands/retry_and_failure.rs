//! Bounded retries, refusals and diagnostics for commands that cannot land.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// A command path that changes the Window Chain still applies its geometry in
/// the same Loop. When a window's facts are unreadable that pass must not
/// silently drop the write and report success: it defers the layout and marks
/// the scheduler dirty so the next reconcile writes the target once the facts
/// are readable.
#[test]
fn command_layout_retries_when_window_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    ));
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "an unreadable window must not be written"
    );
    assert!(
        host.layout_deferred(),
        "the command result must say the layout was deferred, not landed"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a skipped command layout must schedule the retry");
    assert!(mark.contains(slat_engine::DirtyReason::LayoutFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(LogicalWindowId(1)).unwrap().0;
        layouts[&node_id]
    };

    world.borrow_mut().fail_live_window_for = None;
    let reconciles_before = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the retry writes the deferred target geometry once the facts are readable"
    );
}

/// `Unsupported` (no Accessibility / failed event construction) and `Failed`
/// (readback timeout) are terminal outcomes for every mode. The engine must
/// keep its own Space/Focus/layout untouched; only the diagnostic is emitted.
#[test]
fn failed_switches_do_not_mutate_engine_state_in_any_mode() {
    for mode in [
        slat_platform_api::legacy::SpaceSwitchAnimation::System,
        slat_platform_api::legacy::SpaceSwitchAnimation::Stretch,
        slat_platform_api::legacy::SpaceSwitchAnimation::Instant,
    ] {
        for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
            let (mut host, world, diagnostics) = host_with_state_and_config(
                LayoutConfig {
                    space_switch_animation: mode,
                    space_stretch_duration_ms: 120,
                    ..LayoutConfig::default()
                },
                TestStandIns::default().into(),
                Box::new(TestInteraction),
                Box::new(FakeStageManager::default()),
            );
            world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
            host.start();

            let current_space = host.spaces.current_space();
            let tree = current_view(&host.spaces).spine_tree().clone();
            let activated = world.borrow().activated.clone();
            let writes = world.borrow().writes;
            let reported = diagnostics.0.borrow().len();
            world.borrow_mut().switch_space_outcome = outcome;

            assert_eq!(
                host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
                SpaceSwitchCommandOutcome::from(outcome),
                "mode {mode:?}, outcome {outcome:?}"
            );
            assert_eq!(
                world.borrow().space_switch_modes,
                vec![mode],
                "the mode still reached the platform"
            );
            assert_eq!(host.spaces.current_space(), current_space);
            assert_eq!(current_view(&host.spaces).spine_tree(), tree);
            assert_eq!(world.borrow().activated, activated);
            assert_eq!(world.borrow().writes, writes);
            assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
            let events = diagnostics.0.borrow();
            let failure = events
                .iter()
                .skip(reported)
                .find(|event| event.message == "Space switch failed")
                .unwrap_or_else(|| panic!("mode {mode:?} outcome {outcome:?} has a diagnostic"));
            assert_eq!(
                failure.level,
                slat_platform_api::legacy::DiagnosticLevel::Error
            );
            assert_eq!(
                failure.fields.get("outcome"),
                Some(&outcome.as_str().to_string())
            );
        }
    }
}

#[test]
fn follow_failure_after_full_move_keeps_engine_on_source_and_reports_moved_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Failed;
    host.start();
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .len(),
        1
    );
    assert_eq!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .len(),
        1,
        "source must retain only the windows that were not moved"
    );
}

#[test]
fn follow_activation_failure_restores_source_space_and_reports_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    let focused = host.focused_window_id().unwrap();
    world.borrow_mut().reject_activation_for = Some(focused);

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(world.borrow().space, SpaceId(7));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
}

pub(crate) fn control_diagnostic_count(diagnostics: &TestDiagnostics) -> usize {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "standin control action")
        .count()
}

#[test]
fn an_unconfirmed_action_clears_on_timeout_and_is_diagnosed() {
    let (mut host, _world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());
    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
    assert!(host.controls_are_pending_for(LogicalWindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(LogicalWindowId(1)));
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "standin control action"
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")),
        "the timeout is diagnosed instead of silently dropping the action"
    );
    assert!(control_diagnostic_count(&diagnostics) >= 2);
}

#[test]
fn an_unconfirmed_minimize_clears_on_timeout_and_is_diagnosed_as_a_notice() {
    let (mut host, world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(LogicalWindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(LogicalWindowId(1)));
    assert!(host.control_grace().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("minimize")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == slat_platform_api::legacy::DiagnosticLevel::Notice
        }),
        "a minimize no fact confirmed is a Notice, not an Error"
    );
    assert!(
        world.borrow().minimize_attempts == vec![WindowId(1)],
        "the timeout does not press again"
    );
}

#[test]
fn a_move_that_never_confirms_fails_after_three_ticks_and_leaves_the_window_in_place() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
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

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "a second unconfirmed readback is still pending"
    );
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "the bounded retry ends in a terminal failure"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the failed window is still reported");
    assert_eq!(window.rule_application.as_deref(), Some("failed"));
    assert!(
        window
            .rule_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("3 reconcile ticks")),
        "{:?}",
        window.rule_detail
    );
    // The window is not hidden, parked, or pulled around: it stays where the
    // platform actually kept it.
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(1)),
        "engine membership was never committed"
    );
    assert!(managed_layers(&host, WindowId(2)).0);
    assert!(
        !host
            .spaces
            .parked_window_ids()
            .contains(&LogicalWindowId(2))
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the write is dispatched once, only readback retries"
    );

    // Terminal: no further attempts.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
}

#[test]
fn a_slot_action_on_a_non_tiling_window_fails_the_whole_action() {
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
            RuleAction::Slot { index: slot(1) },
        )]),
    );
    host.start();
    let mut dialog = scripted_window(2);
    dialog.subrole = Some("AXDialog".into());
    dialog.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(dialog);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("tiling-eligible")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let view = host.spaces.current_view().unwrap();
    assert!(
        !view.window_chain().contains(LogicalWindowId(2)),
        "a non-tiling window is never forced into a slot"
    );
    assert!(view.floating_layer().contains(LogicalWindowId(2)));
}

#[test]
fn an_unreadable_readback_still_runs_out_the_bounded_retry() {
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
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "an unreadable readback still spends the bounded retry"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(1)),
        "the window stays in the Space the engine held"
    );
}

#[test]
fn a_refused_follow_keeps_the_confirmed_move_and_never_switches_the_user() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(2),
                follow: true,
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
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop
        .state()
        .borrow_mut()
        .space_switch_outcomes
        .push_back(SpaceSwitchOutcome::Unsupported);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied),
        "the Space move is confirmed even when follow is refused"
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2))
    );
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "a refused switch never moves the user"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(1)));
}

#[test]
fn a_platform_refusal_or_unsupported_move_fails_the_action_once() {
    for (outcome, reason) in [
        (WindowSpaceMoveOutcome::Failed, "refused"),
        (WindowSpaceMoveOutcome::Unsupported, "cannot move"),
    ] {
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
        desktop
            .state()
            .borrow_mut()
            .move_space_outcomes
            .push_back(outcome);
        host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

        assert_eq!(
            rule_application(&host, WindowId(2)),
            Some(RuleApplication::Failed),
            "{outcome:?}"
        );
        assert!(
            rule_diagnostic_reasons(&diagnostics)
                .iter()
                .any(|detail| detail.contains(reason)),
            "{outcome:?}: {:?}",
            rule_diagnostic_reasons(&diagnostics)
        );
        assert_eq!(
            host.spaces.window_space(LogicalWindowId(2)),
            Some(SpaceId(1)),
            "a refused write never moves engine membership"
        );
        host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
        assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    }
}

#[test]
fn an_indeterminate_dispatch_waits_for_readback_like_a_dispatch() {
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
    desktop
        .state()
        .borrow_mut()
        .move_space_outcomes
        .push_back(WindowSpaceMoveOutcome::Indeterminate);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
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
}

#[test]
fn an_unreadable_live_window_spends_the_bounded_retry_and_fails() {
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
    // The write is already dispatched; the facts needed to read it back now
    // fail, which must still spend the bounded retry.
    desktop
        .state()
        .borrow_mut()
        .unreadable_live_windows
        .insert(WindowId(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed),
        "a read that never succeeds still terminates"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("window facts unreadable")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the write was dispatched once before the readback stopped answering"
    );
}

#[test]
fn a_window_without_a_container_spends_the_bounded_retry_and_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let rule = RuleRef {
        index: 1,
        name: None,
        action: space_index_action(2),
    };
    host.rule_ledgers.decisions.insert(
        LogicalWindowId(2),
        RuleDecision::Matched {
            rule: rule.clone(),
            application: RuleApplication::Pending,
            detail: None,
        },
    );
    let displays = desktop.state().borrow().displays.clone();

    // The window exists and is writable, but no classification ever gave it a
    // container identity (the reachable Space-transition case).
    for _ in 0..3 {
        host.apply_pending_rule_move(WindowId(2), &rule, &displays);
    }

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::detail),
        Some("window has no container identity yet; gave up after 3 reconcile ticks")
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn an_unreadable_window_display_spends_the_bounded_retry_and_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert!(
        host.spaces
            .managed_window_ids()
            .contains(&LogicalWindowId(2))
    );
    let rule = RuleRef {
        index: 1,
        name: None,
        action: RuleAction::Slot { index: slot(1) },
    };
    host.rule_ledgers.decisions.insert(
        LogicalWindowId(2),
        RuleDecision::Matched {
            rule: rule.clone(),
            application: RuleApplication::Pending,
            detail: None,
        },
    );

    // No display inventory at all: the Slot target cannot name a display.
    for _ in 0..3 {
        host.apply_pending_rule_move(WindowId(2), &rule, &[]);
    }

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    let detail = host
        .rule_ledgers
        .decisions
        .get(LogicalWindowId(2))
        .and_then(RuleDecision::detail)
        .unwrap_or_default();
    assert!(detail.contains("display is unreadable"), "{detail}");
}

#[test]
fn a_follow_verification_failure_restores_the_source_space() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // A confirmed move is already committed; only the follow verification
    // fails because the live membership read does not answer.
    let source_space = SpaceId(1);
    let target_space = SpaceId(2);
    host.spaces.ensure_space(target_space);
    let (_, container) = host
        .spaces
        .window_container_id(LogicalWindowId(2))
        .expect("the classified window has a container");
    let _ = host.spaces.move_container_to_space(
        source_space,
        target_space,
        container,
        Rect::default(),
        false,
        FocusOwner::None,
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![target_space]);
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));
    let display = desktop.state().borrow().displays[0].clone();

    let followed =
        host.follow_rule_move(WindowId(2), source_space, &display, target_space, &display);

    assert!(!followed, "the verification did not confirm the window");
    assert_eq!(
        desktop.state().borrow().current_space,
        source_space,
        "a failed follow verification restores the source display"
    );
    assert_eq!(host.spaces.current_space(), Some(source_space));
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(target_space),
        "restoring the display never undoes the confirmed move"
    );
}
