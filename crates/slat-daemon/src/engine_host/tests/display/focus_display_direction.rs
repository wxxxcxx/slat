//! Directional focus-display neighbours, failure fallbacks and Space invariants.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn focus_display_activates_a_window_on_the_directional_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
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

    let outcome = host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
        FocusDirection::Right,
    ));

    assert_eq!(
        outcome,
        slat_platform_api::legacy::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Id(DisplayId(
            "left".into()
        ))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Id(DisplayId(
            "right".into()
        ))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    system_focused(&world, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn focus_display_direction_on_single_display_returns_no_neighbour() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let current_space = host.spaces.current_space();
    let focus_owner = host.focus_owner();
    let tree = current_view(&host.spaces).spine_tree().clone();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let displays = world.borrow().displays.clone();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::NoNeighbour
    );
    assert_eq!(host.spaces.current_space(), current_space);
    assert_eq!(host.focus_owner(), focus_owner);
    assert_eq!(current_view(&host.spaces).spine_tree(), tree.clone());
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().displays, displays);
}

#[test]
fn focus_display_same_display_noop_does_not_store_focus_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Id(DisplayId(
            "test".into()
        ))),
        DisplayFocusOutcome::Noop
    );
    assert_eq!(host.focus_guard.focus_display_id, None);
    assert!(world.borrow().activated.is_empty());
}

#[test]
fn focus_display_activation_and_pointer_failures_leave_local_state_unchanged() {
    for failure in ["activation", "pointer"] {
        let (mut host, world, _) = host_with_state();
        world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
        world.borrow_mut().spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(8)]),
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
        match failure {
            "activation" => world.borrow_mut().reject_activation_for = Some(WindowId(2)),
            "pointer" => {
                world
                    .borrow_mut()
                    .windows
                    .retain(|window| window.id() != WindowId(2));
                world.borrow_mut().reject_pointer_writes = true;
            }
            _ => unreachable!(),
        }
        let current_space = host.spaces.current_space();
        let focus_owner = host.focus_owner();
        let tree = current_view(&host.spaces).spine_tree().clone();
        let floating_order = current_view(&host.spaces).floating_layer().order().to_vec();
        let remembered_focus = host
            .spaces
            .known_spaces()
            .into_iter()
            .map(|space| {
                (
                    space,
                    host.spaces.focus_owner_for_space(space, host.focus_event()),
                )
            })
            .collect::<Vec<_>>();
        let focus_display_id = host.focus_guard.focus_display_id.clone();

        let pointer = world.borrow().pointer;
        let writes = world.borrow().writes;
        let activated = world.borrow().activated.clone();

        assert_eq!(
            host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
                FocusDirection::Right,
            )),
            DisplayFocusOutcome::Failed
        );
        assert_eq!(host.spaces.current_space(), current_space);
        assert_eq!(host.focus_owner(), focus_owner);
        assert_eq!(current_view(&host.spaces).spine_tree(), tree.clone());
        assert_eq!(
            current_view(&host.spaces).floating_layer().order(),
            floating_order.as_slice()
        );
        assert_eq!(
            host.spaces
                .known_spaces()
                .into_iter()
                .map(|space| (
                    space,
                    host.spaces.focus_owner_for_space(space, host.focus_event())
                ))
                .collect::<Vec<_>>(),
            remembered_focus
        );
        assert_eq!(host.focus_guard.focus_display_id, focus_display_id);
        // The engine records no focus and suppresses no activation, so there
        // is no suppressed-focus state left to preserve across the command.
        assert_eq!(world.borrow().pointer, pointer);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().activated, activated);
    }
}

#[test]
fn focus_display_activates_floating_container_when_target_tree_is_empty() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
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
    assert!(
        host.spaces
            .insert_floating_into_space(SpaceId(8), LogicalWindowId(9))
    );
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        slat_platform_api::legacy::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focus_owner(), FocusOwner::Floating(LogicalWindowId(9)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(9)));
}

#[test]
fn focus_display_falls_back_to_the_next_live_window_after_the_frontmost_window_vanishes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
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
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(slat_platform_api::legacy::ContainerNode::split(
                slat_platform_api::legacy::NodeId(500),
                slat_platform_api::legacy::SplitOrientation::Horizontal,
                vec![
                    slat_platform_api::legacy::ContainerNode::leaf(
                        slat_platform_api::legacy::NodeId(501),
                        LogicalWindowId(1),
                    ),
                    slat_platform_api::legacy::ContainerNode::leaf(
                        slat_platform_api::legacy::NodeId(502),
                        LogicalWindowId(2),
                    ),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on_window(WindowId(2)),
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().vanish_activation_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    system_focused(&world, Some(WindowId(1)));
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_node(slat_platform_api::legacy::NodeId(500))
            .is_none()
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(LogicalWindowId(2))
            .is_none()
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(LogicalWindowId(1))
            .is_some()
    );
}

#[test]
fn focus_display_activates_the_focused_window_in_the_target_chain() {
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
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    world.borrow_mut().windows = vec![live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(slat_platform_api::legacy::ContainerNode::split(
                slat_platform_api::legacy::NodeId(500),
                slat_platform_api::legacy::SplitOrientation::Horizontal,
                vec![
                    slat_platform_api::legacy::ContainerNode::leaf(
                        slat_platform_api::legacy::NodeId(501),
                        LogicalWindowId(1),
                    ),
                    slat_platform_api::legacy::ContainerNode::leaf(
                        slat_platform_api::legacy::NodeId(502),
                        LogicalWindowId(2),
                    ),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on_window(WindowId(2)),
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        slat_platform_api::legacy::DisplayFocusOutcome::Focused
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the command activated window 2, so the system focus names it"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

/// Ticket 04, spec §3.3: `display focus` changes which display has the
/// keyboard, never which Space any display shows. Both target paths (a
/// direction and an exact DisplayID) must leave every display's
/// `current_space` equal item by item and issue no platform Space switch.
#[test]
fn focus_display_never_switches_any_display_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    // Give each display a second Space so a hidden switch would be visible.
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(17),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(18),
            kind: SpaceType::UserDesktop,
        },
    ]);
    world.borrow_mut().displays = displays;
    host.start();
    world.borrow_mut().activated.clear();

    let targets = [
        slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
        slat_platform_api::legacy::DisplayTarget::Id(DisplayId("left".into())),
        slat_platform_api::legacy::DisplayTarget::Id(DisplayId("right".into())),
    ];
    for target in targets {
        let before = world
            .borrow()
            .displays
            .iter()
            .map(|display| (display.id.clone(), display.current_space))
            .collect::<Vec<_>>();
        let switches_before = world.borrow().space_switch_requests.len();

        let outcome = host.focus_display_target(target.clone());

        assert_eq!(
            outcome,
            DisplayFocusOutcome::Focused,
            "{target:?} focuses a display"
        );
        assert_eq!(
            world
                .borrow()
                .displays
                .iter()
                .map(|display| (display.id.clone(), display.current_space))
                .collect::<Vec<_>>(),
            before,
            "{target:?} must not change any display's current Space"
        );
        assert_eq!(
            world.borrow().space_switch_requests.len(),
            switches_before,
            "{target:?} must not call the platform Space switch"
        );
    }
}

/// A display focus that has no window to activate needs no Focus Owner, so an
/// unreadable focus fact must not fail it: the engine reads focus only where a
/// command actually needs it.
#[test]
fn a_pointer_only_display_focus_survives_an_unreadable_focus_fact() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([(WindowId(1), vec![SpaceId(7)])]);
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
    // Space 8 has no managed window, so the target display gets the pointer.
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().fail_focused_now = true;

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
}
