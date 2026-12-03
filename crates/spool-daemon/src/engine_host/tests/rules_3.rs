use super::*;

#[test]
fn a_background_space_window_never_gets_a_decision_or_first_seen_claim() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    let background = scripted_window(2);
    let shared_pid = background.window.pid;
    let mut visible = scripted_window(3);
    visible.window.pid = shared_pid;
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        // A platform adapter that enumerates every window and leaves the
        // Space decision to the caller.
        state.ignore_display_space_filter = true;
        state.windows.push(background);
        state.windows.push(visible);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.rule_ledgers.decisions.contains(WindowId(2)),
        "a window on a background Space is not a rule candidate"
    );
    assert_eq!(
        host.rule_ledgers.first_window_for(shared_pid),
        Some(WindowId(3)),
        "the background window never claims first-seen only to make the visible one miss"
    );
    assert_eq!(managed_layers(&host, WindowId(3)), (false, true));
}

#[test]
fn rules_explain_reports_the_matched_rule_and_matches_the_dump() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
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

    let explain = host.explain_rule_window(WindowId(2));
    assert_eq!(explain.exists, Some(true));
    assert!(explain.managed);
    assert!(explain.rules_enabled);
    assert!(!explain.undone);
    let decision = explain.decision.expect("a decision was recorded");
    assert_eq!(
        decision.rule,
        Some(spool_ipc::DumpRule {
            index: 1,
            name: Some("scripted-floats".into()),
            action: "floating".into(),
        })
    );
    assert_eq!(decision.application.as_deref(), Some("applied"));
    let facts = explain.facts.expect("live facts are readable");
    assert_eq!(facts.app_name.value.as_deref(), Some("Scripted"));
    assert!(
        facts.bundle_id.known,
        "the scripted pid answers a readable (absent) bundle id"
    );
    assert_eq!(facts.bundle_id.value, None);

    // The `rule` field in `status --windows` is the same decision.
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the floating window is in the dump");
    assert_eq!(window.rule, decision.rule);
    assert_eq!(
        window.rule_application.as_deref(),
        decision.application.as_deref()
    );
}

#[test]
fn rules_explain_distinguishes_no_match_unmanaged_not_found_and_unreadable() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.never".into()),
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

    // A window that existed at startup was never adopted: the Decision says
    // so, and `status --windows` prints the same terminal state.
    let existing = host.explain_rule_window(WindowId(1));
    assert!(matches!(
        &existing.decision,
        Some(spool_ipc::RuleDecisionReport {
            rule: None,
            application: Some(application),
            ..
        }) if application == "notAdopted"
    ));
    assert!(
        existing
            .notes
            .iter()
            .any(|note| note.contains("adoptExisting=false")),
        "{:?}",
        existing.notes
    );
    let dump = host.dump_snapshot();
    let existing_row = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 1)
        .expect("the baseline window is managed");
    assert_eq!(existing_row.rule_application.as_deref(), Some("notAdopted"));

    let evaluated = host.explain_rule_window(WindowId(2));
    assert!(matches!(
        &evaluated.decision,
        Some(spool_ipc::RuleDecisionReport {
            rule: None,
            application: None,
            ..
        })
    ));
    assert!(
        !evaluated
            .notes
            .iter()
            .any(|note| note.contains("adoptExisting=false")),
        "a new window was evaluated normally: {:?}",
        evaluated.notes
    );

    let missing = host.explain_rule_window(WindowId(999));
    assert_eq!(missing.exists, Some(false));
    assert!(!missing.managed);
    assert!(missing.facts.is_none());

    desktop
        .state()
        .borrow_mut()
        .unreadable_live_windows
        .insert(WindowId(2));
    let unreadable = host.explain_rule_window(WindowId(2));
    assert_eq!(unreadable.exists, None, "an unreadable read is not absence");
    assert!(unreadable.facts.is_none());
    assert!(
        unreadable
            .notes
            .iter()
            .any(|note| note.contains("unreadable")),
        "{:?}",
        unreadable.notes
    );
}

pub(crate) fn moved_window_host(
    scenario: ScriptedScenario,
    desktop: &ScriptedDesktop,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.spaces.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "fixture: the rule move is committed"
    );
    host
}

#[test]
fn rules_undo_moves_a_rule_moved_window_back_and_clears_its_state() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    assert!(host.rule_ledgers.decisions.contains(WindowId(2)));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert_eq!(report.target_space, Some(1));
    assert_eq!(report.from_space, Some(2));
    assert!(report.cleared_decision);
    assert_eq!(
        host.spaces.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership follows the confirmed platform move"
    );
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)]),
        "the platform was asked to move the window back"
    );
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone),
        "the Decision ledger owns the terminal undone state"
    );
    let explain = host.explain_rule_window(WindowId(2));
    assert!(explain.undone);
    assert_eq!(
        explain
            .decision
            .as_ref()
            .and_then(|decision| decision.application.as_deref()),
        Some("undone")
    );
    assert!(explain.decision.as_ref().is_some_and(|d| d.rule.is_none()));
    let dump = host.dump_snapshot();
    let row = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the returned window is managed");
    assert_eq!(row.rule_application.as_deref(), Some("undone"));
    assert!(row.rule.is_none());

    // A second undo is an explicit no-op instead of a second move.
    let moves_after_first = desktop.state().borrow().space_moves.len();
    let second = host.undo_rule_window(WindowId(2));
    assert_eq!(second.outcome, "alreadyVisible");
    assert!(!second.cleared_decision);
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        moves_after_first
    );

    // The still-matching rule must not move the window straight back.
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        moves_after_first
    );
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn rules_undo_reports_partial_when_the_engine_commit_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    // Make the engine believe the window is already home while the platform
    // still reports it on the target Space. The platform move then succeeds
    // but the same-Space engine commit is rejected.
    let (engine_space, container) = host
        .spaces
        .window_container_id(WindowId(2))
        .expect("the rule move gave the window a container");
    assert_eq!(engine_space, SpaceId(2));
    let frame = desktop.state().borrow().displays[0].visible_frame;
    assert!(matches!(
        host.spaces
            .move_container_to_space(SpaceId(2), SpaceId(1), container, frame, false),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    ));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(
        report.outcome, "partial",
        "a failed engine commit is not a clean move: {report:?}"
    );
    assert!(
        report
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("engine membership")),
        "{report:?}"
    );
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)]),
        "the platform move itself did land"
    );
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}

#[test]
fn rules_undo_does_not_need_a_session_decision() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    // Simulate a daemon restart: the Decision ledger is empty, the window is
    // still on another Space.
    host.rule_ledgers.decisions.remove(WindowId(2));
    host.rule_ledgers.take_move_attempt(WindowId(2));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert!(!report.cleared_decision);
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(1)));
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}

#[test]
fn rules_undo_works_on_a_fresh_host_and_still_matching_rule() {
    // A fresh daemon (no Decision, no engine container) against the state a
    // previous session left: the window sits on another Space.
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop.state().borrow_mut().move_applies_membership = true;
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    // adoptExisting=false leaves the pre-existing window unadopted.
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)])
    );
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
    // The rule still matches the window, but the terminal Undone state keeps
    // it from moving again after the reconcile adopts the visible Space.
    let moves = desktop.state().borrow().space_moves.len();
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), moves);
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn rules_undo_clears_a_rule_class_override_without_moving_the_window() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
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
    assert_eq!(
        host.spaces.rule_class_override(WindowId(2)),
        Some(WindowClass::Floating)
    );

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "alreadyVisible");
    assert!(report.cleared_decision);
    assert!(report.cleared_class_override);
    assert_eq!(host.spaces.rule_class_override(WindowId(2)), None);
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}
