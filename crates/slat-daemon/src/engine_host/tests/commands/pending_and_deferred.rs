//! Bindings that wait for a target: pending switches and deferred moves.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// A binding for the override slot, standing in for a tap callback press.
pub(crate) fn switch_binding(
    target: slat_platform_api::legacy::SpaceTarget,
) -> slat_platform_api::legacy::KeyBinding {
    slat_platform_api::legacy::KeyBinding {
        chord: slat_platform_api::legacy::KeyChord::parse("alt+2").unwrap(),
        command: slat_platform_api::legacy::HotkeyCommand::SwitchSpace(target),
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The second press arrives while the first is still in flight and parks
    // in the slot; the first switch then completes with its readback confirmed.
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
    ))));

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        &[LogicalWindowId(3), LogicalWindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );
    // The system reports the window the command activated.
    host.note_focus_event(Some(WindowId(4)));
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(9))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        &[LogicalWindowId(3), LogicalWindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );
    // The system reports the window the command activated.
    host.note_focus_event(Some(WindowId(4)));
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded,
        "the interrupted switch reports superseded, not a failure"
    );
    assert_eq!(world.borrow().space_switch_origins, vec![None]);
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(9))),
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
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().space_switch_origins[2],
        None,
        "a confirmed switch must clear the in-flight origin"
    );
}

#[test]
fn a_pending_rebuild_waits_for_the_target_space_and_then_presents_exactly_once() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);

    // The window's Space goes to the background and the stand-in follows the
    // new front Space, which is exactly the reported defect.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1"],
        "a background target Space must not be rebuilt behind the user's back"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    // Returning to the target Space rebuilds the stand-in once.
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1", "present:1"],
        "the target Space becoming visible rebuilds once and only once"
    );
    assert_eq!(standins.presentations.borrow().len(), 2);
}

#[test]
fn a_user_move_during_deferred_wins_before_the_window_becomes_writable() {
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
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    // The user moves the window to an unrelated Space while it is still
    // unwritable; the rule must not pull it to the target later.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the deferred action never dispatches after the user move"
    );
}
