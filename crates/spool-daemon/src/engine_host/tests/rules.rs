use super::*;

#[test]
fn a_rule_that_claims_the_window_before_the_fast_path_keeps_it_out_of_the_chain() {
    let (mut host, world, _) = host_with_state();
    // Rules are installed before the first reconcile so the
    // `adoptExisting = false` baseline closes only the windows that already
    // existed. A rule installed later would treat the new window as existing
    // too, which is a different case (covered by the next test).
    host.set_rule_set(spool_domain::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![spool_domain::WindowRule {
            name: Some("float synthetic".into()),
            matches: spool_domain::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: spool_domain::RuleAction::Floating,
        }],
    });
    host.start();
    absorb_settled_layout_echoes(&mut host);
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
        host.engine.is_floating_container(window_id),
        "the rule's verdict is what classification saw"
    );
    assert!(
        !current_view(&host.engine)
            .window_chain()
            .contains(window_id),
        "the window never joins the Window Chain"
    );
}

#[test]
fn adopt_existing_false_keeps_a_pre_existing_window_out_of_the_fast_path() {
    let (mut host, world, _) = host_with_state();
    // The window exists before the daemon's rule baseline is taken, so
    // `adoptExisting = false` must leave it to the ordinary classifier rather
    // than let the fast path apply a rule to it on a re-announcement.
    host.set_rule_set(spool_domain::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![spool_domain::WindowRule {
            name: Some("ignore".into()),
            matches: spool_domain::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: spool_domain::RuleAction::Ignore,
        }],
    });
    host.start();
    absorb_settled_layout_echoes(&mut host);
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
        !host.engine.is_floating_container(WindowId(1)),
        "the ignore rule never ran for a window the baseline already closed"
    );
    assert!(
        current_view(&host.engine)
            .window_chain()
            .contains(WindowId(1)),
        "the pre-existing window keeps its Chain slot"
    );
}

#[test]
fn a_rule_move_dismisses_a_snapshot_proxy_and_rebuilds_it_in_the_target_visible_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    // The display lists both Spaces so `index = 2` can name the target.
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("test".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Test".into(),
        is_active: true,
    }];
    host.set_rule_set(RuleSet {
        enabled: true,
        adopt_existing: true,
        rules: vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )],
    });
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the proxied window starts out covered"
    );

    // The rule dispatches to Space #8; the platform then reports it.
    host.sync_windows(spool_domain::PassOrigin::Background);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(1))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(8)),
        "engine membership commits after readback"
    );
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "the source Space's proxy is dismissed before any rebuild"
    );

    // Make the target Space visible: the moved window is still too large for
    // its container there, so its proxy must be presented again. The platform
    // reports the new stand-in on the target Space, as a real present would.
    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.displays[0].current_space = Some(SpaceId(8));
        world
            .spaces
            .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the proxy is rebuilt in the target Visible Space"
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .contains(WindowId(2))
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
    host.sync_windows(spool_domain::PassOrigin::Background);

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

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        managed_layers(&host, WindowId(2)),
        (true, false),
        "an unreadable fact keeps the conservative classification and records no decision"
    );
    assert!(!host.rule_ledgers.decisions.contains(WindowId(2)));
    assert!(rule_diagnostics(&diagnostics).is_empty());

    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Ok(Some("com.example.rules".into())));
    host.sync_windows(spool_domain::PassOrigin::Background);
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

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(matches!(
        host.rule_ledgers.decisions.get(WindowId(2)),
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(host.rule_ledgers.decisions.contains(WindowId(2)));
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Ignored)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(!host.rule_ledgers.decisions.contains(WindowId(2)));
    assert_eq!(host.engine.rule_class_override(WindowId(2)), None);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(host.rule_ledgers.decisions.get(WindowId(2)).is_none());
}
