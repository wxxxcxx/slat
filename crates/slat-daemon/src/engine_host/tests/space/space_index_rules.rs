//! Space Index rules: membership readback, owner display and lower-numbered moves.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn a_space_index_rule_moves_a_new_window_only_after_membership_readback() {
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
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // The first pass classified the window into the visible Space and
    // dispatched the platform move; nothing is committed before readback.
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(1))
    );
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))],
        "one platform move for the window"
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    assert!(
        rule_diagnostics(&diagnostics).is_empty(),
        "an unconfirmed move is not a decision line yet"
    );
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow defaults to false; the user keeps their Space"
    );

    // The platform now reports the target Space. Engine membership may only
    // commit from this confirmed fact.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2))
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("space")
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the moved window is in the dump");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));
    assert_eq!(window.space_id, 2);

    // Later passes never replay the action.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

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
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(1))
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    // Index 1 is resolved on the window's Owner Display (the second one), so
    // it names Space #8. The focus display would have named Space #1 instead.
    let state = desktop.state();
    assert_eq!(
        state.borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(8))]
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(9)),
        "engine membership still waits for readback"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(8))
    );
}

/// RM-SPACE-002: a move to a *lower* numbered Space must read its source from
/// the moving window, not from the container id.
///
/// Tiling ContainerIDs are Spine leaf ids keyed by slot (`t:1` is slot 0), so
/// the same id exists in every Space with a window in that slot. Resolving the
/// source Space by scanning known Spaces in id order answers the lowest Space,
/// which for a high-to-low move is the target itself and reads as `Noop`.
#[test]
fn moving_a_container_to_a_lower_numbered_space_moves_instead_of_noop() {
    let (mut host, world, _) = host_with_state();
    let source_space = SpaceId(3987);
    let target_space = SpaceId(1);
    {
        let mut world = world.borrow_mut();
        world.space = target_space;
        world.spaces.insert(WindowId(1), vec![target_space]);
        world.spaces.insert(WindowId(2), vec![target_space]);
        world.displays = vec![single_display_with_spaces(target_space.0, source_space.0)];
    }
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    // Ascending move: Space 1 -> Space 3987 leaves one chain member in each
    // Space, so both now expose the slot-0 Spine leaf id `t:1`.
    assert_eq!(
        host.move_focused_container_to_space(
            slat_platform_api::legacy::SpaceTarget::Id(source_space),
            false
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );

    world.borrow_mut().space = source_space;
    world.borrow_mut().displays[0].current_space = Some(source_space);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(target_space),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved,
        "moving from Space 3987 back to Space 1 must not read as already-in-target"
    );
    let mut target_windows = host.spaces.window_ids_for_space(target_space);
    target_windows.sort_unstable();
    assert_eq!(target_windows, vec![LogicalWindowId(1), LogicalWindowId(2)]);
    assert!(
        host.spaces
            .window_ids_for_space(source_space)
            .iter()
            .all(|window_id| *window_id != LogicalWindowId(1)),
        "the moved window left Space 3987"
    );
}
