//! What the focus command presents: nothing. Since the Focus Backdrop was
//! retired (focus-truth-monocle ticket 02) a focus change draws no band; these
//! tests keep driving the presentation pass through every coverage branch so a
//! regrown focus band is caught at each one.

use super::super::*;

#[test]
fn focus_command_activates_the_winner_and_presents_no_band() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a focus move paints no backdrop surface"
    );

    host.execute(EngineCommand::Toggle);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
}

#[test]
fn disabled_backdrop_config_still_presents_no_band() {
    let zero_padding = spool_domain::LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: zero_padding,
            backdrop: spool_domain::BackdropConfig {
                enabled: false,
                ..spool_domain::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "backdrop.enabled = false presents nothing, focused tiling window or not"
    );
}

#[test]
fn a_focus_move_to_a_full_screen_winner_presents_no_band() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .expect("winner is a live window")
        .is_full_screen = true;

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a full-screen winner still paints no backdrop band"
    );
}

#[test]
fn a_focus_move_presents_no_band_while_the_snapshot_is_pending() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "an invalidated snapshot and a refused live read paint no band either"
    );
}

#[test]
fn a_focus_move_presents_no_band_when_the_coverage_fact_is_unknown() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "an unknown coverage fact paints no band"
    );
}

#[test]
fn focus_command_hides_for_a_known_full_screen_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: None,
            is_full_screen: true,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a known full-screen fact must keep the border from being drawn"
    );
}

#[test]
fn a_focus_move_to_a_screen_covering_frame_presents_no_band() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: false,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a remembered frame that covers the visible frame must count as coverage"
    );
}

#[test]
fn a_newer_coverage_fact_still_presents_no_band() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(Rect::new(0.0, 25.0, 400.0, 300.0)),
            is_full_screen: false,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Left,
        floating_entry: None,
    });
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a newer non-covering fact paints no band either"
    );
}

#[test]
fn focus_command_in_the_visible_space_activates_without_switching() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "a window already in the Visible Space needs no switch"
    );
}

#[test]
fn focus_command_refuses_activation_when_the_live_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_spaces_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(result, EngineCommandResult::Focused { .. }));
    assert!(
        world.borrow().activated.is_empty(),
        "an unreadable live Space membership fails closed"
    );
    assert!(world.borrow().space_switch_requests.is_empty());
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the unreadable membership is diagnosed once"
    );
}
