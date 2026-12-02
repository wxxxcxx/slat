use super::*;

#[test]
fn externally_moved_user_floating_container_stays_floating_in_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "StandardWindow"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    let _ = host.request_reconcile();

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
}

/// RM-RECON-001, second admission path: a window that leaves the current
/// Space is re-inserted into the target Space's membership. A readable read
/// that says it cannot tile must send it to that Space's Floating Layer, not
/// its Window Chain.
///
/// Inserting it into the chain would grow the target chain by a Slot that a
/// later classification demotes, so the chain length would change twice for a
/// window that was never eligible. This is the release-build analogue of the
/// probe seed's boot-time defect.
#[test]
fn a_non_resizable_window_moving_to_another_space_joins_its_floating_layer() {
    let moved = WindowId(9);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(moved));
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert_eq!(host.engine.window_space(moved), Some(SpaceId(7)));
    assert!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .contains(moved),
        "the fixture starts as a chain member"
    );

    // The window leaves for Space 8 and reports that it cannot be resized.
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == moved)
        .unwrap()
        .is_resizable = false;

    let _ = host.request_reconcile();

    assert_eq!(host.engine.window_space(moved), Some(SpaceId(8)));
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(moved),
        "a non-resizable window joins the target's Floating Layer"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty(),
        "it earns no Window Chain slot in the target Space"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(8))
            .unwrap()
            .ratios()
            .len(),
        0,
        "the target chain never grows a ratio for the moved window"
    );
}

#[test]
fn a_floating_rule_applies_once_to_a_new_window_and_the_user_toggle_wins() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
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

    // The window that existed at startup is never adopted (adoptExisting=false).
    assert!(managed_layers(&host, WindowId(1)).0);

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("rule").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        decisions[0].fields.get("name").map(String::as_str),
        Some("scripted-floats")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("floating")
    );
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert!(
        decisions[0]
            .fields
            .values()
            .all(|value| !value.contains("Scripted 2")),
        "window titles never enter diagnostic bodies"
    );

    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the rule-floated window is in the dump");
    let rule = window.rule.as_ref().expect("dump names the matched rule");
    assert_eq!(rule.index, 1);
    assert_eq!(rule.name.as_deref(), Some("scripted-floats"));
    assert_eq!(rule.action, "floating");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));

    // Reconciles do not replay the rule.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);

    // The user toggles it back to Tiled; the rule must not pull it back.
    assert!(host.engine.focus_floating_window(WindowId(2)));
    host.execute(EngineCommand::ToggleFloating);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}

#[test]
fn a_user_toggle_adopts_a_rule_ignored_window_as_floating() {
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
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));

    // The user focuses the ignored window and presses the toggle chord.
    desktop.state().borrow_mut().focused = Some(scripted_window(2));
    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "the user's toggle clears the rule override"
    );
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );

    // A later reconcile keeps the user's choice and does not replay the rule.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_floating_window_migrates_as_a_floating_container() {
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
    let mut panel = scripted_window(2);
    panel.subrole = Some("AXDialog".into());
    panel.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(panel);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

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
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "a floating window keeps its layer while changing Space"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(2))
            .is_none_or(|tree| tree.all_window_ids().is_empty()),
        "a floating window never joins the target chain"
    );
}

#[test]
fn a_failed_space_and_floating_action_rolls_the_floating_override_back() {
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
                target: RuleSpaceTarget::Index(9),
                follow: false,
                floating: true,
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
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "a failed action leaves no part of itself behind"
    );

    // The next classification is the classifier's, not the rule's.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}
