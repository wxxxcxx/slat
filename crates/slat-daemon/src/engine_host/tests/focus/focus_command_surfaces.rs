//! What the focus command presents: nothing. Since the Focus Backdrop was
//! retired (focus-truth-monocle ticket 02) a focus change draws no band; these
//! tests keep driving the presentation pass through every coverage branch so a
//! regrown focus band is caught at each one.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn focus_command_activates_the_winner_and_presents_the_focused_border() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(LogicalWindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&Some(vec![slat_platform_api::legacy::BackdropSurface {
            key: slat_platform_api::legacy::BackdropSurfaceKey::Focused,
            state: slat_platform_api::legacy::BackdropState::Focused,
            // Left container of the two-window fixture (1/phi split of 1000pt).
            rect: slat_platform_api::legacy::Rect::new(0.0, 25.0, 618.0339887498949, 750.0),
            corner_radius: 16.0,
        }])),
        "a focus move paints the resident focused border on the winner's container"
    );

    host.execute(EngineCommand::Toggle);
    assert!(
        world.borrow().backdrop.last().is_some(),
        "Toggle still drives a backdrop pass"
    );
}

#[test]
fn disabled_backdrop_config_still_presents_no_band() {
    let zero_padding = slat_platform_api::legacy::LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: zero_padding,
            backdrop: slat_platform_api::legacy::BackdropConfig {
                enabled: false,
                ..slat_platform_api::legacy::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        TestStandIns::default().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));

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
fn focus_command_in_the_visible_space_activates_without_switching() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            focused_window: Some(LogicalWindowId(2)),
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
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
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

#[test]
fn focus_navigation_with_no_focused_window_activates_the_first_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = None;
    world.borrow_mut().focused_now = None;
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(1)),
            focused_window: Some(LogicalWindowId(1)),
            changed: true,
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
}
