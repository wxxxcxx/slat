use super::*;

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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(1)), (true, false));
    host.set_rule_set(startup_rule_set(vec![rule]));

    // The rule was decided while the window waited; the origin is the Space it
    // was managed in.
    host.rule_ledgers.decisions.insert(
        WindowId(1),
        RuleDecision::Matched {
            rule: rule_ref.clone(),
            application: RuleApplication::Deferred,
            detail: None,
        },
    );
    host.remember_rule_move_origin(WindowId(1), Some(SpaceId(1)));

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
