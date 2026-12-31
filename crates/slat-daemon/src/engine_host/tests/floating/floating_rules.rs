//! Floating rules, migration between Spaces and override rollback.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);

    // The user toggles it back to Tiled; the rule must not pull it back.
    assert!(host.spaces.focus_floating_window(LogicalWindowId(2)));
    scripted_focus(&desktop, Some(WindowId(2)));
    host.note_focus_event(Some(WindowId(2)));
    host.execute(EngineCommand::ToggleFloating);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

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
        Some(SpaceId(2)),
        "a floating window keeps its layer while changing Space"
    );
    assert!(
        host.spaces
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.spaces.rule_class_override(LogicalWindowId(2)),
        None,
        "a failed action leaves no part of itself behind"
    );

    // The next classification is the classifier's, not the rule's.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}
