use super::*;

#[test]
fn a_space_index_out_of_range_fails_with_a_diagnostic_and_no_write() {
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
            space_index_action(3),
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
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("out of range")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "an out-of-range index is never approximated by a nearby Space"
    );
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn an_unreadable_display_space_inventory_defers_the_index_resolution() {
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
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred),
        "an unreadable Space inventory is not an out-of-range index"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("no readable Space inventory")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );

    // Once the inventory is readable the same decision applies.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
}

#[test]
fn a_space_index_resolves_against_the_windows_owner_display() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(1),
        )]),
    );
    host.start();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.displays.push(DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1440.0, 0.0, 1440.0, 900.0),
            visible_frame: Rect::new(1440.0, 25.0, 1440.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(9)),
            name: "Second".into(),
            is_active: false,
        });
        state.windows.push(scripted_window(2));
        state.window_spaces.insert(WindowId(2), vec![SpaceId(9)]);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    // Index 1 is resolved on the window's Owner Display (the second one), so
    // it names Space #8. The focus display would have named Space #1 instead.
    let state = desktop.state();
    assert_eq!(
        state.borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(8))]
    );
    assert_eq!(
        host.spaces.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "engine membership still waits for readback"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(8)));
}

#[test]
fn an_unreadable_space_id_inventory_defers_and_a_readable_absence_fails() {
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
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows(spool_domain::PassOrigin::Background);
    let decision = host.rule_ledgers.decisions.get(WindowId(2)).unwrap();
    assert_eq!(decision.application(), Some(RuleApplication::Deferred));
    assert!(
        decision
            .detail()
            .is_some_and(|detail| detail.contains("unreadable")),
        "{:?}",
        decision.detail()
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // A readable inventory that lists neither Space #9 is a real absence.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("does not exist")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
}
