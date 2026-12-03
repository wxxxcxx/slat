use super::*;

/// A command path that changes the Window Chain still applies its geometry in
/// the same Loop. When a window's facts are unreadable that pass must not
/// silently drop the write and report success: it defers the layout and marks
/// the scheduler dirty so the next reconcile writes the target once the facts
/// are readable.
#[test]
fn command_layout_retries_when_window_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    ));
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "an unreadable window must not be written"
    );
    assert!(
        host.layout_deferred(),
        "the command result must say the layout was deferred, not landed"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a skipped command layout must schedule the retry");
    assert!(mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(WindowId(1)).unwrap().0;
        layouts[&node_id]
    };

    world.borrow_mut().fail_live_window_for = None;
    let reconciles_before = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the retry writes the deferred target geometry once the facts are readable"
    );
}

#[test]
fn moving_a_window_to_a_hidden_space_keeps_focus_on_the_source_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1)]
    );
    assert_eq!(host.spaces.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert_eq!(world.borrow().spaces[&WindowId(1)], vec![SpaceId(8)]);
    assert_eq!(world.borrow().spaces[&WindowId(2)], vec![SpaceId(7)]);
}

#[test]
fn moving_a_window_submits_exactly_that_window_once() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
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
        WindowId(3),
        Rect::new(0.0, 25.0, 1000.0, 750.0),
    ));
    host.spaces.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1)]
    );
}

#[test]
fn moving_a_window_with_desktop_io_disabled_does_not_adopt_unrelated_windows() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    host.disable_desktop_io_for_e2e();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert!(
        !host
            .spaces
            .window_ids_for_space(SpaceId(8))
            .contains(&WindowId(3))
    );
}

#[test]
fn moving_with_follow_switches_to_the_target_space_and_focuses_the_container() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(focused));
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&focused)
    );
    assert_eq!(world.borrow().space, SpaceId(8));
}

/// A binding for the override slot, standing in for a tap callback press.
pub(crate) fn switch_binding(target: spool_domain::SpaceTarget) -> spool_domain::KeyBinding {
    spool_domain::KeyBinding {
        chord: spool_domain::KeyChord::parse("alt+2").unwrap(),
        command: spool_domain::HotkeyCommand::SwitchSpace(target),
    }
}

/// Latest target wins, revised (ADR-0039): the gesture transport is
/// step-relative, so a switch dispatched while another transition is still in
/// flight must not post a gesture of its own. The deterministic stand-in for
/// "the same binding pressed twice, the second press landing mid-readback":
/// the first switch completes and is confirmed, the second press waits in the
/// override slot, and the follow-up dispatch finds the display already at the
/// target — Noop, with no second gesture posted. Stacking two gestures here is
/// what landed one Space past the target on the real machine.
#[test]
fn same_binding_pressed_twice_posts_no_second_gesture() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The second press arrives while the first is still in flight and parks
    // in the slot; the first switch then completes with its readback confirmed.
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(8))),
    ))));

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop,
        "the repeat press must find the display already at the target"
    );
    assert_eq!(
        world.borrow().space_switch_requests.len(),
        1,
        "the repeat press must not post a second gesture"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
}

/// The tail skip is keyed on the pending request resolving to a *different*
/// Space: with a newer target waiting, the completed switch must not lay out
/// or activate a Space the user is already leaving.
#[test]
fn a_pending_different_target_skips_the_switch_tail() {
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
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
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
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(9))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().activated.len(),
        activated_before_switch,
        "a newer, different target must skip the activation tail of the Space it replaces"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
}

/// A pending request for the *same* Space the switch just confirmed is a
/// repeat press of the same binding: the user is staying, so the tail (layout,
/// activation) must still run and the follow-up dispatch is a Noop.
#[test]
fn a_pending_same_target_keeps_the_switch_tail() {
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
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(8))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)],
        "a repeat press of the same binding must keep the tail: the user stays here"
    );
}

/// Immediate redirection (ADR-0039 third revision): a switch whose readback
/// was cut short by a newer request hands its target to the next dispatch as
/// the gesture origin — the superseding gesture chains its steps from the
/// in-flight transition's target instead of the stale live current. Once a
/// switch confirms, the origin is cleared so nothing chains from it again.
#[test]
fn a_superseded_switch_hands_its_target_to_the_next_dispatch() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    // A display whose order contains 7, 8 and 9 for the redirect target.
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
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Superseded;
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded,
        "the interrupted switch reports superseded, not a failure"
    );
    assert_eq!(world.borrow().space_switch_origins, vec![None]);
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().space_switch_origins[1],
        Some(SpaceId(8)),
        "the redirect must chain its steps from the in-flight target, \
         not the pre-transition Space"
    );

    // The redirect confirmed: nothing is in flight any more.
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().space_switch_origins[2],
        None,
        "a confirmed switch must clear the in-flight origin"
    );
}
