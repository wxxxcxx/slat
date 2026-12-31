//! Which rule claims a window, and how unreadable facts defer that decision.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn a_rule_that_claims_the_window_before_the_fast_path_keeps_it_out_of_the_chain() {
    let (mut host, world, _) = host_with_state();
    // Rules are installed before the first reconcile so the
    // `adoptExisting = false` baseline closes only the windows that already
    // existed. A rule installed later would treat the new window as existing
    // too, which is a different case (covered by the next test).
    host.set_rule_set(slat_platform_api::legacy::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![slat_platform_api::legacy::WindowRule {
            name: Some("float synthetic".into()),
            matches: slat_platform_api::legacy::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: slat_platform_api::legacy::RuleAction::Floating,
        }],
    });
    host.start();
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a rule-floating window owes no tiled write, not even on the fast path"
    );
    assert!(
        host.spaces
            .is_floating_container(legacy_surface_to_logical(window_id)),
        "the rule's verdict is what classification saw"
    );
    assert!(
        !current_view(&host.spaces)
            .window_chain()
            .contains(legacy_surface_to_logical(window_id)),
        "the window never joins the Window Chain"
    );
}

#[test]
fn adopt_existing_false_keeps_a_pre_existing_window_out_of_the_fast_path() {
    let (mut host, world, _) = host_with_state();
    // The window exists before the daemon's rule baseline is taken, so
    // `adoptExisting = false` must leave it to the ordinary classifier rather
    // than let the fast path apply a rule to it on a re-announcement.
    host.set_rule_set(slat_platform_api::legacy::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![slat_platform_api::legacy::WindowRule {
            name: Some("ignore".into()),
            matches: slat_platform_api::legacy::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: slat_platform_api::legacy::RuleAction::Ignore,
        }],
    });
    host.start();
    let _ = host.scheduler.take_for_tick();

    // Window 1 was in the startup inventory. Its second announcement is what a
    // Space change produces, not a new window.
    let writes_before = world.borrow().writes;
    host.on_window_fact(WindowFactChange::Appeared(WindowId(1)));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "an already-placed window owes no write"
    );
    assert!(
        !host.spaces.is_floating_container(LogicalWindowId(1)),
        "the ignore rule never ran for a window the baseline already closed"
    );
    assert!(
        current_view(&host.spaces)
            .window_chain()
            .contains(LogicalWindowId(1)),
        "the pre-existing window keeps its Chain slot"
    );
}

#[test]
fn an_ignore_rule_leaves_the_window_completely_unmanaged_with_no_geometry_write() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let writes = scenario.writer.writes();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    let writes_before = writes.borrow().len();

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    assert!(
        !host
            .spaces
            .managed_window_ids()
            .contains(&LogicalWindowId(2))
    );
    assert!(
        writes.borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "an ignored window is never written: {:?}",
        &writes.borrow()[writes_before..]
    );
    assert_eq!(
        rule_diagnostics(&diagnostics)[0]
            .fields
            .get("action")
            .map(String::as_str),
        Some("ignore")
    );

    // Later reconciles do not let the classifier pull it back in, and the
    // decision is not replayed.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_window_with_no_matching_rule_behaves_exactly_like_today() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .contains(LogicalWindowId(2))
    );
}

#[test]
fn the_first_matching_rule_wins_and_later_rules_do_not_apply() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let matcher = || RuleMatch {
        app_name: Some("Scripted".into()),
        ..Default::default()
    };
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![
            named_rule("first-ignores", matcher(), RuleAction::Ignore),
            named_rule("second-floats", matcher(), RuleAction::Floating),
        ]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].fields.get("rule").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        decisions[0].fields.get("name").map(String::as_str),
        Some("first-ignores")
    );
}

#[test]
fn an_unreadable_bundle_id_defers_the_decision_until_a_later_readable_pass() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.rules".into()),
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
    let pid = scripted_window(2).window.pid;
    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Err(ReadError::Timeout("NSRunningApplication".into())));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        managed_layers(&host, WindowId(2)),
        (true, false),
        "an unreadable fact keeps the conservative classification and records no decision"
    );
    assert!(!host.rule_ledgers.decisions.contains(LogicalWindowId(2)));
    assert!(rule_diagnostics(&diagnostics).is_empty());

    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Ok(Some("com.example.rules".into())));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_definite_absent_bundle_id_is_a_no_match_and_is_not_retried() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.rules".into()),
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
    let pid = scripted_window(2).window.pid;
    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Ok(None));

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(matches!(
        host.rule_ledgers.decisions.get(LogicalWindowId(2)),
        Some(RuleDecision::NoMatch)
    ));
    assert!(rule_diagnostics(&diagnostics).is_empty());
}

#[test]
fn a_vanished_window_drops_its_decision_and_class_override() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert!(host.rule_ledgers.decisions.contains(LogicalWindowId(2)));
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        Some(WindowClass::Ignored)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert!(!host.rule_ledgers.decisions.contains(LogicalWindowId(2)));
    assert_eq!(host.spaces.rule_class_override(LogicalWindowId(2)), None);
}

#[test]
fn a_disabled_rule_set_evaluates_nothing() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        RuleSet {
            enabled: false,
            ..rule_set(vec![window_rule(
                RuleMatch {
                    app_name: Some("Scripted".into()),
                    ..Default::default()
                },
                RuleAction::Ignore,
            )])
        },
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .is_none()
    );
}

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // Q16: a minimized window is still a match candidate; the move waits.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason == "window is not writable yet")
    );
    assert!(
        !host
            .spaces
            .managed_window_ids()
            .contains(&LogicalWindowId(2))
    );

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        !host.rule_ledgers.decisions.contains(LogicalWindowId(2)),
        "a window on a background Space is not a rule candidate"
    );
    assert_eq!(
        host.rule_ledgers.first_window_for(shared_pid),
        Some(LogicalWindowId(3)),
        "the background window never claims first-seen only to make the visible one miss"
    );
    assert_eq!(managed_layers(&host, WindowId(3)), (false, true));
}
