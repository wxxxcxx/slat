//! Adopting existing windows and diagnosing rule episodes.

use super::super::*;
use super::dump_rule_source;
use slat_platform_api::legacy::LogicalWindowId;

// ---- Window rules: startup adoption (ticket 06) -------------------------

#[test]
fn adopt_existing_true_adopts_a_visible_startup_window_once() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // The window existed before the daemon started, and the rule dispatched a
    // move for it exactly like it would for a new window.
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Pending)
    );
    assert_eq!(
        dump_rule_source(&host, WindowId(1)).as_deref(),
        Some("startup")
    );
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("adoptExisting").map(String::as_str),
        Some("true")
    );
    assert_eq!(fields.get("evaluated").map(String::as_str), Some("1"));
    assert_eq!(fields.get("notAdopted").map(String::as_str), Some("0"));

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

    // One Decision, never replayed: later ticks do not dispatch again.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);

    let explain = host.explain_rule_window(WindowId(1));
    assert_eq!(explain.source.as_deref(), Some("startup"));
    assert!(
        explain
            .notes
            .iter()
            .any(|note| note.contains("adopted at startup")),
        "{:?}",
        explain.notes
    );
}

#[test]
fn adopt_existing_false_leaves_startup_windows_to_the_classifier() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "ignore-scripted",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // The safe default: an existing window never enters the rule pipeline.
    assert_eq!(
        host.rule_ledgers.decisions.get(LogicalWindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(host.spaces.rule_class_override(LogicalWindowId(1)), None);
    assert_eq!(managed_layers(&host, WindowId(1)), (true, false));
    assert_eq!(
        host.rule_ledgers.decisions.get(LogicalWindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        dump_rule_source(&host, WindowId(1)).as_deref(),
        Some("startup")
    );

    // A window that appears afterwards is adjudicated normally.
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        Some(WindowClass::Ignored)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.explain_rule_window(WindowId(2)).source.as_deref(),
        Some("new"),
        "a window that appeared after startup is labelled as new"
    );
}

#[test]
fn adopt_existing_true_does_not_adopt_a_window_outside_the_visible_space() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut background = scripted_window(2);
        background.window.is_on_screen = false;
        state.windows.push(background);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(1)),
        Some(WindowClass::Floating)
    );
    // ADR-0034: a window on another Space has no current AX facts, so the
    // startup pass does not adopt it and never guesses its Space.
    assert_eq!(
        host.rule_ledgers.decisions.get(LogicalWindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(host.spaces.rule_class_override(LogicalWindowId(2)), None);
    assert!(
        !host
            .spaces
            .managed_window_ids()
            .contains(&LogicalWindowId(2)),
        "a background-Space window is not managed on startup"
    );
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(fields.get("evaluated").map(String::as_str), Some("1"));
    assert_eq!(fields.get("notAdopted").map(String::as_str), Some("1"));

    let explain = host.explain_rule_window(WindowId(2));
    assert_eq!(explain.source.as_deref(), Some("startup"));
    assert!(
        explain
            .notes
            .iter()
            .any(|note| note.contains("ADR-0034") && note.contains("not adopted")),
        "{:?}",
        explain.notes
    );

    // Visiting that Space later does not retroactively adopt it.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.current_space = SpaceId(2);
        state.displays[0].current_space = Some(SpaceId(2));
        // WindowServer marks a window on-screen again when its Space becomes
        // visible; ADR-0034 gives it current facts at that point.
        state.windows[1].window.is_on_screen = true;
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers.decisions.get(LogicalWindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2)),
        "the window is classified normally once its Space is visible"
    );
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        None,
        "a normal classification never runs the rule that was not adopted"
    );
}

#[test]
fn adopt_existing_true_defers_a_minimized_startup_window_without_waking_it() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut minimized = scripted_window(1);
        minimized.is_minimized = true;
        minimized.window.is_on_screen = false;
        state.windows.push(minimized);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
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

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason == "window is not writable yet")
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "startup adoption never wakes, parks or writes a minimized window"
    );
    assert!(
        desktop.state().borrow().windows[0].is_minimized,
        "the rule never restores the minimized window itself"
    );

    // Restoring it makes the deferred action dispatch exactly once.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_minimized = false;
        state.windows[0].window.is_on_screen = true;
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
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "a restored window is retried once, not on every tick"
    );
}

#[test]
fn adopt_existing_true_defers_a_hidden_startup_window_until_it_is_unhidden() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut hidden = scripted_window(1);
        hidden.is_hidden = true;
        hidden.window.is_on_screen = false;
        state.windows.push(hidden);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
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
        "startup adoption never changes a hidden window's state to apply a rule"
    );

    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_hidden = false;
        state.windows[0].window.is_on_screen = true;
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
}

#[test]
fn rule_diagnostics_emit_one_line_per_episode_and_never_a_title() {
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

    // Episode 1: deferred (fullscreen), then applied once writable.
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // Episode 2: a move that never confirms ends in exactly one failure.
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    for _ in 0..3 {
        host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    }
    // Repeated ticks add no diagnostic.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    let decisions = rule_diagnostics(&diagnostics);
    let rendered = decisions
        .iter()
        .map(|event| {
            (
                event.fields.get("window").cloned().unwrap_or_default(),
                event.fields.get("result").cloned().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rendered,
        vec![
            ("2".into(), "deferred".into()),
            ("2".into(), "applied".into()),
            ("3".into(), "failed".into()),
        ],
        "{decisions:?}"
    );
    for event in &decisions {
        assert!(
            event
                .fields
                .values()
                .all(|value| !value.contains("Scripted 2") && !value.contains("Scripted 3")),
            "window titles never enter diagnostic bodies: {event:?}"
        );
    }
}
