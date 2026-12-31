//! Target resolution and platform mode for explicit and relative Space switches.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop
    );
}

#[test]
fn space_switch_passes_the_configured_mode_to_the_platform_and_updates_engine_state() {
    for (config, expected_mode) in [
        (
            LayoutConfig::default(),
            slat_platform_api::legacy::SpaceSwitchAnimation::System,
        ),
        (
            LayoutConfig {
                space_switch_animation: slat_platform_api::legacy::SpaceSwitchAnimation::Instant,
                ..LayoutConfig::default()
            },
            slat_platform_api::legacy::SpaceSwitchAnimation::Instant,
        ),
        (
            LayoutConfig {
                space_switch_animation: slat_platform_api::legacy::SpaceSwitchAnimation::Stretch,
                space_stretch_duration_ms: 120,
                ..LayoutConfig::default()
            },
            slat_platform_api::legacy::SpaceSwitchAnimation::Stretch,
        ),
    ] {
        let expected_duration_ms = config.space_stretch_duration_ms;
        let (mut host, world, _) = host_with_state_and_config(
            config,
            TestStandIns::default().into(),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        (
            None,
            slat_platform_api::legacy::SpaceSwitchAnimation::System,
            250,
        ),
        (
            Some(slat_platform_api::legacy::SpaceSwitchAnimation::System),
            slat_platform_api::legacy::SpaceSwitchAnimation::System,
            400,
        ),
        (
            Some(slat_platform_api::legacy::SpaceSwitchAnimation::Stretch),
            slat_platform_api::legacy::SpaceSwitchAnimation::Stretch,
            120,
        ),
        (
            Some(slat_platform_api::legacy::SpaceSwitchAnimation::Instant),
            slat_platform_api::legacy::SpaceSwitchAnimation::Instant,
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
            TestStandIns::default().into(),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Index(2)),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Index(3)),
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
    assert_eq!(
        failure.level,
        slat_platform_api::legacy::DiagnosticLevel::Error
    );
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Step(
            slat_platform_api::legacy::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::StepWrap(
            slat_platform_api::legacy::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_target_activates_the_window_the_focus_event_names() {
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
        &[LogicalWindowId(3), LogicalWindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    // The command names the window it resolved; the engine records no focus.
    let outcome = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );
    assert!(matches!(
        outcome,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(4)),
            ..
        }
    ));
    // The command activated 4, so the system reports it as focused.
    host.note_focus_event(Some(WindowId(4)));
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)]
    );

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    world.borrow_mut().reject_activation_for = Some(WindowId(4));
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
}

#[test]
fn relative_space_switch_steps_onto_a_fullscreen_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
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
                id: SpaceId(456),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Step(
            slat_platform_api::legacy::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(456)));
    assert_eq!(
        world.borrow().space_switch_requests,
        vec![(SpaceId(456), DisplayId("main".into()))],
        "a fullscreen Space is a real step, not a skipped entry"
    );
}

#[test]
fn focus_display_empty_target_warps_pointer_and_persists_for_relative_space_switch() {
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
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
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
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let activated_before_focus = world.borrow().activated.clone();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().activated, activated_before_focus);
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));

    // A pointer-only display focus warps the pointer; it does not move the
    // system focus. The engine follows the focus event, so the next reconcile
    // brings it back to the Space that owns the focused window.
    let _ = host.request_reconcile();
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));

    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let _ = host.request_reconcile();
    // Space 7 is the only Space its display lists, so a relative step wraps.
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Step(
            slat_platform_api::legacy::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
}
