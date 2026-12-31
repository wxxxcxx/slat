//! Moving a window to another Space or container, with and without follow.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn moving_a_window_to_a_hidden_space_keeps_focus_on_the_source_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(2)]
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(1)]
    );
    assert_eq!(host.focus_owner(), FocusOwner::Tiling(LogicalWindowId(2)));
    assert_eq!(world.borrow().spaces[&WindowId(1)], vec![SpaceId(8)]);
    assert_eq!(world.borrow().spaces[&WindowId(2)], vec![SpaceId(7)]);
}

#[test]
fn moving_a_window_submits_exactly_that_window_once() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))]
    );
}

#[test]
fn moving_a_window_into_a_nonempty_target_chain_appends_after_its_focus_without_retiling() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(8)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    assert!(host.spaces.insert_into_space(
        SpaceId(8),
        LogicalWindowId(3),
        Rect::new(0.0, 25.0, 1000.0, 750.0),
        FocusOwner::None,
    ));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(2)]
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(1)]
    );
}

#[test]
fn moving_a_window_with_desktop_io_disabled_does_not_adopt_unrelated_windows() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.disable_desktop_io_for_e2e();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(2)]
    );
    assert!(
        !host
            .spaces
            .window_ids_for_space(SpaceId(8))
            .contains(&LogicalWindowId(3))
    );
}

#[test]
fn moving_with_follow_switches_to_the_target_space_and_focuses_the_container() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    let focused = host.focused_window_id().unwrap();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(focused));
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&legacy_surface_to_logical(focused))
    );
    assert_eq!(world.borrow().space, SpaceId(8));
}

#[test]
fn following_a_moved_split_container_activates_a_descendant_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current().focused_on_root(),
    );
    // The system, not the engine, names the window a command acts on.
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().activated.clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert!(
        world
            .borrow()
            .activated
            .iter()
            .any(|window_id| [WindowId(1), WindowId(2)].contains(window_id)),
        "a split root must activate one of its descendant windows"
    );
}

#[test]
fn a_space_id_target_moves_a_window_after_readback() {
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
                target: RuleSpaceTarget::Id(SpaceId(2)),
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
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
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2))
    );
}
