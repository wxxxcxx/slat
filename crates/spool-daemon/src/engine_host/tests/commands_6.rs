use super::*;

/// §4.4 / Q7: a confirmed move whose `--follow` activation fails returns
/// `movedFollowFailed` and leaves the window in the *target* Space. It must
/// not roll the window back to the source; the next reconcile converges.
#[test]
fn a_display_move_follow_failure_keeps_the_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().reject_activation_for = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );

    // The window stays where the platform and engine committed it: the target
    // Space. Follow failure does not undo the membership move.
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(8)],
        "the platform membership keeps the window in the target Space"
    );
    assert_eq!(host.engine.window_space(WindowId(1)), Some(SpaceId(8)));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(1)),
        "the engine commits the container into the target Space tree"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(2)],
        "the source Space does not keep the moved window"
    );
    // The follow path tries to restore the *source display's* Space view after
    // the refused activation (ADR-0013); that is a Space switch on the source
    // display, not a rollback of the membership move.
    assert!(
        world
            .borrow()
            .space_switch_requests
            .iter()
            .any(|(space, _)| *space == SpaceId(7)),
        "follow failure returns the source display to the source Space"
    );
}

#[test]
fn follow_activation_failure_restores_source_space_and_reports_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();
    world.borrow_mut().reject_activation_for = Some(focused);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(world.borrow().space, SpaceId(7));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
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
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "a background target Space must not be rebuilt behind the user's back"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    // Returning to the target Space rebuilds the stand-in once.
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the target Space becoming visible rebuilds once and only once"
    );
    assert_eq!(standins.presentations.borrow().len(), 2);
}

// ---------------------------------------------------------------------------
// Activation Space invariant: command path (ticket space-activation/02)
// ---------------------------------------------------------------------------

#[test]
fn directional_focus_never_switches_to_the_target_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    // The engine still holds Window 2 in Space 7's chain; the live desktop is
    // the authority, and it reports Window 2 on Space 8.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    world.borrow_mut().activated.clear();
    world.borrow_mut().activation_order.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    let activated = world.borrow().activated.clone();
    let switch_requests = world.borrow().space_switch_requests.clone();
    let order = world.borrow().activation_order.clone();
    assert!(
        activated.is_empty(),
        "directional navigation must not activate a window outside the Visible Space: {activated:?}"
    );
    assert!(
        switch_requests.is_empty(),
        "directional navigation never switches Spaces: {switch_requests:?}"
    );
    assert!(
        order.is_empty(),
        "neither a Space switch nor an activation happened: {order:?}"
    );
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the refusal is diagnosed once"
    );
}

pub(crate) fn control_diagnostic_count(diagnostics: &TestDiagnostics) -> usize {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "standin control action")
        .count()
}

#[test]
fn an_unconfirmed_action_clears_on_timeout_and_is_diagnosed() {
    let (mut host, _world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "standin control action"
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")),
        "the timeout is diagnosed instead of silently dropping the action"
    );
    assert!(control_diagnostic_count(&diagnostics) >= 2);
}

#[test]
fn an_unconfirmed_minimize_clears_on_timeout_and_is_diagnosed_as_a_notice() {
    let (mut host, world, standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(standins.control_grace.borrow().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("minimize")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == spool_domain::DiagnosticLevel::Notice
        }),
        "a minimize no fact confirmed is a Notice, not an Error"
    );
    assert!(
        world.borrow().minimize_attempts == vec![WindowId(1)],
        "the timeout does not press again"
    );
}

#[test]
fn a_move_that_never_confirms_fails_after_three_ticks_and_leaves_the_window_in_place() {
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "a second unconfirmed readback is still pending"
    );
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "the bounded retry ends in a terminal failure"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the failed window is still reported");
    assert_eq!(window.rule_application.as_deref(), Some("failed"));
    assert!(
        window
            .rule_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("3 reconcile ticks")),
        "{:?}",
        window.rule_detail
    );
    // The window is not hidden, parked, or pulled around: it stays where the
    // platform actually kept it.
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership was never committed"
    );
    assert!(managed_layers(&host, WindowId(2)).0);
    assert!(!host.engine.parked_window_ids().contains(&WindowId(2)));
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the write is dispatched once, only readback retries"
    );

    // Terminal: no further attempts.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
}

#[test]
fn a_slot_action_on_a_non_tiling_window_fails_the_whole_action() {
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
            RuleAction::Slot { index: slot(1) },
        )]),
    );
    host.start();
    let mut dialog = scripted_window(2);
    dialog.subrole = Some("AXDialog".into());
    dialog.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(dialog);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("tiling-eligible")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let view = host.engine.current_space_view().unwrap();
    assert!(
        !view.window_chain().contains(WindowId(2)),
        "a non-tiling window is never forced into a slot"
    );
    assert!(view.floating_layer().contains(WindowId(2)));
}

#[test]
fn follow_true_switches_the_display_only_after_the_move_is_confirmed() {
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
                target: RuleSpaceTarget::Index(2),
                follow: true,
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
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow waits for the confirmed move"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(desktop.state().borrow().current_space, SpaceId(2));
    assert_eq!(host.engine.current_space(), Some(SpaceId(2)));
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}

#[test]
fn an_unreadable_readback_still_runs_out_the_bounded_retry() {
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
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "an unreadable readback still spends the bounded retry"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "the window stays in the Space the engine held"
    );
}
