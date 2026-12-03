use super::*;

#[test]
fn switch_space_platform_failures_do_not_mutate_engine_layout_or_focus() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
        let current_space = host.spaces.current_space();
        let tree = current_view(&host.spaces).spine_tree().clone();
        let activated = world.borrow().activated.clone();
        let writes = world.borrow().writes;
        let reported = diagnostics.0.borrow().len();
        world.borrow_mut().switch_space_outcome = outcome;

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::from(outcome)
        );
        assert_eq!(host.spaces.current_space(), current_space);
        assert_eq!(current_view(&host.spaces).spine_tree(), tree.clone());
        assert_eq!(world.borrow().activated, activated);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
        let events = diagnostics.0.borrow();
        let failure = events
            .iter()
            .skip(reported)
            .find(|event| event.message == "Space switch failed")
            .expect("a failed Space switch leaves a diagnostic");
        assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
        assert_eq!(
            failure.fields.get("outcome"),
            Some(&outcome.as_str().to_string())
        );
        assert_eq!(failure.fields.get("space"), Some(&"8".to_string()));
        assert_eq!(failure.fields.get("display"), Some(&"main".to_string()));
    }
}

#[test]
fn unsupported_window_space_bridge_does_not_mutate_the_container_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let before = current_view(&host.spaces).spine_tree().all_window_ids();
    world.borrow_mut().window_move_outcome = WindowSpaceMoveOutcome::Unsupported;

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Unsupported);
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        before
    );
}

#[test]
fn switch_space_target_updates_the_focus_display_space_and_can_be_a_noop() {
    let (mut host, world, _) = host_with_state();
    let display = DisplayInfo {
        id: DisplayId("main".into()),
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
        name: "Main".into(),
        is_active: true,
    };
    world.borrow_mut().displays = vec![display];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop
    );
}

#[test]
fn space_switch_passes_the_configured_mode_to_the_platform_and_updates_engine_state() {
    for (config, expected_mode) in [
        (
            LayoutConfig::default(),
            spool_domain::SpaceSwitchAnimation::System,
        ),
        (
            LayoutConfig {
                space_switch_animation: spool_domain::SpaceSwitchAnimation::Instant,
                ..LayoutConfig::default()
            },
            spool_domain::SpaceSwitchAnimation::Instant,
        ),
        (
            LayoutConfig {
                space_switch_animation: spool_domain::SpaceSwitchAnimation::Stretch,
                space_stretch_duration_ms: 120,
                ..LayoutConfig::default()
            },
            spool_domain::SpaceSwitchAnimation::Stretch,
        ),
    ] {
        let expected_duration_ms = config.space_stretch_duration_ms;
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(TestStandIns::default()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::Switched
        );
        assert_eq!(world.borrow().space_switch_requests.len(), 1);
        assert_eq!(world.borrow().space_switch_modes, vec![expected_mode]);
        assert_eq!(
            world.borrow().space_switch_durations_ms,
            vec![expected_duration_ms]
        );
        assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
        assert_eq!(
            host.focus_guard.focus_display_id,
            Some(world.borrow().displays[0].id.clone())
        );
    }
}

/// The mode is a user-visible choice made in config and carried through the
/// daemon's only platform seam. The fake records the exact mode/duration pair,
/// so a regression that re-routes a mode to another transport is caught here
/// without touching the WindowServer (the real transports are ticket 04).
#[test]
fn every_space_switch_mode_reaches_the_platform_with_its_configured_duration() {
    for (configured, mode, duration) in [
        // No new config keys: the default is the system transition.
        (None, spool_domain::SpaceSwitchAnimation::System, 250),
        (
            Some(spool_domain::SpaceSwitchAnimation::System),
            spool_domain::SpaceSwitchAnimation::System,
            400,
        ),
        (
            Some(spool_domain::SpaceSwitchAnimation::Stretch),
            spool_domain::SpaceSwitchAnimation::Stretch,
            120,
        ),
        (
            Some(spool_domain::SpaceSwitchAnimation::Instant),
            spool_domain::SpaceSwitchAnimation::Instant,
            250,
        ),
    ] {
        let config = match configured {
            Some(animation) => LayoutConfig {
                space_switch_animation: animation,
                space_stretch_duration_ms: duration,
                ..LayoutConfig::default()
            },
            None => LayoutConfig::default(),
        };
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(TestStandIns::default()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::Switched,
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_requests,
            vec![(SpaceId(8), DisplayId("main".into()))],
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_modes,
            vec![mode],
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_durations_ms,
            vec![duration],
            "mode {mode:?}"
        );
        assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    }
}

#[test]
fn space_index_switches_to_the_nth_space_and_an_out_of_range_index_fails_loudly() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let reported = diagnostics.0.borrow().len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(2)),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(3)),
        SpaceSwitchCommandOutcome::Failed
    );
    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(8)),
        "an out-of-range index must not switch anywhere"
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(reported)
        .find(|event| event.message == "Space index out of range")
        .expect("an out-of-range Space index leaves a diagnostic");
    assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
    assert_eq!(failure.fields.get("display"), Some(&"main".to_string()));
    assert_eq!(failure.fields.get("requestedIndex"), Some(&"3".to_string()));
    assert_eq!(
        failure.fields.get("availableSpaces"),
        Some(&"2".to_string())
    );
    assert_eq!(
        failure.fields.get("reason"),
        Some(&"display has only 2 Spaces; requested index 3".to_string())
    );
}

#[test]
fn switch_space_to_empty_secondary_space_keeps_focus_display_for_relative_targets() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 25.0, 1000.0, 750.0),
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
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_target_activates_the_active_leaf_of_remembered_split_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(2)),
        live_window(WindowId(3)),
        live_window(WindowId(4)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
    );
    assert!(matches!(
        host.spaces.focus_owner(),
        FocusOwner::Tiling(WindowId(4))
    ));
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)]
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    world.borrow_mut().reject_activation_for = Some(WindowId(4));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::SwitchedFocusFailed
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_platform_noop_commits_local_state_and_reports_switched() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Noop;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
}

#[test]
fn tree_payload_reports_remembered_focus_for_each_initialized_space() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
    );

    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));

    let payload = host.tree_payload();
    let spaces = payload["spaces"].as_array().unwrap();
    let focused_in = |space_id: &str| {
        spaces
            .iter()
            .find(|space| space["spaceId"] == space_id)
            .and_then(|space| focused_window(&space["tree"]))
    };

    assert_eq!(focused_in("7"), Some("2"), "{payload}");
    assert_eq!(focused_in("8"), Some("4"), "{payload}");
}

#[test]
fn tree_payload_falls_back_when_hidden_space_focused_container_is_removed() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    host.spaces.remove_from_space(SpaceId(8), WindowId(4));

    let payload = host.tree_payload();
    let hidden_space = payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap();

    assert_eq!(focused_window(&hidden_space["tree"]), Some("3"));
}
