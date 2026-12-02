use super::*;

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
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied),
        "the Space move is confirmed even when follow is refused"
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "a refused switch never moves the user"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(1)));
}

#[test]
fn a_space_id_target_moves_a_window_after_readback() {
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
                target: RuleSpaceTarget::Id(SpaceId(2)),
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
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
        host.sync_windows(spool_domain::PassOrigin::Background);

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
            host.engine.window_space(WindowId(2)),
            Some(SpaceId(1)),
            "a refused write never moves engine membership"
        );
        host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    // The write is already dispatched; the facts needed to read it back now
    // fail, which must still spend the bounded retry.
    desktop
        .state()
        .borrow_mut()
        .unreadable_live_windows
        .insert(WindowId(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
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
        WindowId(2),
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
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(host.engine.managed_window_ids().contains(&WindowId(2)));
    let rule = RuleRef {
        index: 1,
        name: None,
        action: RuleAction::Slot { index: slot(1) },
    };
    host.rule_ledgers.decisions.insert(
        WindowId(2),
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
        .get(WindowId(2))
        .and_then(RuleDecision::detail)
        .unwrap_or_default();
    assert!(detail.contains("display is unreadable"), "{detail}");
}

#[test]
fn a_user_move_during_deferred_wins_before_the_window_becomes_writable() {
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
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    // The user moves the window to an unrelated Space while it is still
    // unwritable; the rule must not pull it to the target later.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the deferred action never dispatches after the user move"
    );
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    // A confirmed move is already committed; only the follow verification
    // fails because the live membership read does not answer.
    let source_space = SpaceId(1);
    let target_space = SpaceId(2);
    host.engine.ensure_space(target_space);
    let (_, container) = host
        .engine
        .window_container_id(WindowId(2))
        .expect("the classified window has a container");
    let _ = host.engine.move_container_to_space(
        source_space,
        target_space,
        container,
        Rect::default(),
        false,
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
    assert_eq!(host.engine.current_space(), Some(source_space));
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(target_space),
        "restoring the display never undoes the confirmed move"
    );
}
