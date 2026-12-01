use super::*;

#[test]
fn a_title_regex_rule_reads_only_current_facts() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                title_regex: Some(TitlePattern::new("^Scripted 2$").unwrap()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

    // A different current title stops matching; the recorded decision keeps
    // the window where the user saw it (rules never replay).
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .title = Some("Renamed".into());
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
}

/// `ruleSource` from the same dump projection `spool status --windows` prints.
pub(crate) fn dump_rule_source(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<String> {
    let dump = host.dump_snapshot();
    dump.displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_source
        .clone()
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    let view = host.engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(2), WindowId(1)],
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![WindowId(1), WindowId(2)],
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
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        rule_application(&host, WindowId(3)),
        Some(RuleApplication::Applied)
    );
    let tree = host
        .engine
        .tree_for_space(SpaceId(2))
        .expect("the target Space is now known");
    assert_eq!(
        tree.all_window_ids(),
        vec![WindowId(3), WindowId(2)],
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
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(managed_layers(&host, WindowId(2)).0);

    // The user switches the window to floating while the rule waits for
    // readback. The container the move started from no longer exists.
    host.engine
        .set_rule_class_override(WindowId(2), WindowClass::Floating);
    host.sync_windows(spool_domain::PassOrigin::Background);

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
    host.sync_windows(spool_domain::PassOrigin::Background);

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
    host.sync_windows(spool_domain::PassOrigin::Background);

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
fn a_minimized_window_matches_and_defers_until_restored() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut minimized = scripted_window(2);
    minimized.is_minimized = true;
    minimized.window.is_on_screen = false;
    desktop.state().borrow_mut().windows.push(minimized);
    host.sync_windows(spool_domain::PassOrigin::Background);

    // Q16: a minimized window is still a match candidate; the move waits.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason == "window is not writable yet")
    );
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_minimized = false;
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .window
        .is_on_screen = true;
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))],
        "restoring the window makes the deferred action dispatch"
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
