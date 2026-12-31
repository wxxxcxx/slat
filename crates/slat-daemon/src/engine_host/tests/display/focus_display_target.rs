//! Choosing the target window inside another display and activating it.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// `focusDisplay` resolves relative directions from the focus display, and the
/// focus display takes its answer from the ownership rule (ADR-0035). Both
/// displays show the focused window's Space, so the active one owns it; the
/// deleted rule picked the first display in inventory order.
#[test]
fn focus_display_uses_the_owner_rule_when_two_displays_show_the_same_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(7));
    displays[0].is_active = false;
    displays[1].is_active = true;
    world.borrow_mut().displays = displays.clone();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));

    assert_eq!(
        host.focus_display(&displays).map(|display| display.id),
        Some(DisplayId("right".into())),
        "the active display showing the focused window's Space is the focus display"
    );
}

#[test]
fn focus_display_skips_wrong_space_and_unreadable_membership_candidates() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(8)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(8), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(10)]),
    ]);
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
                    id: SpaceId(10),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    world.borrow_mut().fail_spaces_for = Some(WindowId(8));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_a_candidate_that_vanishes_before_activation() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().vanish_activation_for = Some(WindowId(9));
    let left_display = DisplayInfo {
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
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_unreadable_windows_before_the_frontmost_managed_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().fail_live_window_for = Some(WindowId(9));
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_ignores_non_normal_layer_windows_in_front() {
    let (mut host, world, _) = host_with_state();
    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    world.borrow_mut().windows = vec![dock, live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_all_vanished_candidates_fall_back_to_pointer_only() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().vanish_all_activations = true;
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));
    assert!(world.borrow().activated.is_empty());
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focus_owner(), FocusOwner::None);
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
}

#[test]
fn focus_display_upserts_a_new_frontmost_window_into_an_existing_target_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(4)),
        live_window(WindowId(3)),
        live_window(WindowId(2)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[LogicalWindowId(2), LogicalWindowId(3)],
        Rect::new(1000.0, 25.0, 1200.0, 850.0),
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(4)));
    assert_eq!(host.focused_window_id(), Some(WindowId(4)));
    assert_eq!(world.borrow().activated, vec![WindowId(4)]);
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(LogicalWindowId(4))
            .is_some()
    );
}

#[test]
fn focus_display_activates_the_frontmost_managed_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
    ]);
    // CG window order is front-to-back; the first target-space window is latest.
    world.borrow_mut().windows = vec![
        live_window(WindowId(3)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[LogicalWindowId(2), LogicalWindowId(3)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        slat_platform_api::legacy::DisplayFocusOutcome::Focused
    );
    system_focused(&world, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(world.borrow().activated, vec![WindowId(3)]);
}
