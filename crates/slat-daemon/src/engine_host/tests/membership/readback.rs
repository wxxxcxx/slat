//! Deferring and confirming Space membership reads and writebacks.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn an_unreadable_membership_readback_defers_instead_of_failing() {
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
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "an unreadable readback is not evidence the move failed"
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(1)),
        "engine membership stays uncommitted"
    );

    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .clear();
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
fn a_platform_that_applies_membership_immediately_confirms_on_the_next_tick() {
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
    desktop.state().borrow_mut().move_applies_membership = true;
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "the dispatch tick still waits for the next reconcile's read"
    );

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
fn a_startup_window_with_unreadable_membership_resolves_against_the_visible_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        for id in [1u32, 2] {
            let mut minimized = scripted_window(id);
            minimized.is_minimized = true;
            minimized.window.is_on_screen = false;
            state.windows.push(minimized);
        }
        // The baseline cannot read where either window lives.
        state.unreadable_window_spaces.insert(WindowId(1));
        state.unreadable_window_spaces.insert(WindowId(2));
        // The platform adapter enumerates every window and leaves the Space
        // decision to the caller, so the hidden window reaches the rule
        // candidate filter instead of being dropped by display scoping.
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        !host.rule_ledgers.decisions.contains(LogicalWindowId(1))
            && !host.rule_ledgers.decisions.contains(LogicalWindowId(2)),
        "an unreadable startup membership records no Decision"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("membershipUnreadable").map(String::as_str),
        Some("2")
    );

    // Once readable, each window resolves against the visible Space: the
    // hidden one closes as notAdopted even though it is minimized, the
    // visible one is adopted like any startup window.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.unreadable_window_spaces.clear();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers.decisions.get(LogicalWindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "neither resolution may move a window that is still minimized"
    );
}
