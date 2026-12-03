use super::*;

#[test]
fn a_target_space_visibility_flip_allows_a_new_rebuild_round() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let abandoned = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space rebuild abandoned")
        .count();
    assert_eq!(abandoned, 1, "the window abandons after three failures");

    // The target Space leaves the foreground and comes back: one visibility
    // flip clears the abandonment flag and allows a new round.
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let rebuild_counts = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        rebuild_counts.last().map(String::as_str),
        Some("0"),
        "the new round starts from a zero failure count: {rebuild_counts:?}"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the flip allows one more rebuild attempt"
    );
}

#[test]
fn a_window_that_moved_while_pending_rebuilds_in_its_current_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );

    // The real window moves to another Known Space while its rebuild is
    // pending.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(9)]);
    world.borrow_mut().space = SpaceId(9);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let expected_spaces = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("expectedSpace").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        expected_spaces.last().map(String::as_str),
        Some("9"),
        "the rebuild follows the window into its current Space: {expected_spaces:?}"
    );
    let rebuild_rect = standins.presentations.borrow().last().map(|entry| entry.1);
    assert_eq!(
        rebuild_rect,
        Some(DomainRect::new(6.0, 31.0, 988.0, 738.0)),
        "the rebuild uses the current Space's cached rect"
    );
}

#[test]
fn space_change_never_presents_surfaces_for_a_space_no_display_shows() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    // The user just left Space 7; `SpaceChanged` reaches the daemon before the
    // next reconcile adopts the new Space, so the engine still names the Space
    // it is leaving.
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::SpaceChanged);

    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "a per-Space window binds to the frontmost Space on first order-in; \
         Space 8 must not receive surfaces while Space 7 is the only visible Space: {:?}",
        world.backdrop_spaces
    );
    assert!(
        world
            .backdrop_spaces
            .iter()
            .zip(&world.backdrop)
            .any(|(space, surfaces)| *space == Some(SpaceId(8)) && surfaces.is_none()),
        "the stale Space must be cleared, not left holding its last surfaces: {:?}",
        world.backdrop_spaces
    );
}

/// Reconciling every Visible Space adopts them in `BTreeMap` order, so the
/// model ends on whichever Space it visited last. When the active display
/// cannot name its current Space, that traversal residue must not become the
/// answer: the pass falls back to the current Space from before the traversal
/// (ADR-0032 constraint 1's boundary — no derived state without a fact behind
/// it). The active Space reader answers with Space 8 here, so only that
/// fallback can produce Space 7.
#[test]
fn multi_display_sync_restores_the_space_the_pass_started_on_when_the_active_display_reports_none()
{
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_with_an_active_display_reporting_no_current_space(SpaceId(7), SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the Space from before the traversal is still Visible, so it must win \
         over both the last Space the traversal adopted and the active Space reader"
    );
    assert_eq!(
        world.borrow().backdrop_spaces.last(),
        Some(&Some(SpaceId(7))),
        "the backdrop must be presented on the restored Space, not the \
         traversal residue: {:?}",
        world.borrow().backdrop_spaces
    );
}

/// The active display's report is a live fact and outranks the current Space
/// from before the traversal, which is only a remembered position.
#[test]
fn multi_display_sync_prefers_the_active_display_space_over_the_starting_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    // The model sits on Space 8 while the active display shows Space 7.
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the active display's current Space outranks the starting Space"
    );
}

/// When the starting Space is no longer Visible it is not a usable fallback;
/// the dedicated active-Space reader answers instead. It reports Space 10,
/// which is neither the starting Space nor the traversal residue.
#[test]
fn multi_display_sync_falls_back_to_the_active_space_reader_when_the_starting_space_is_gone() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(10);

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(10)),
        "a starting Space that is no longer Visible hands the decision to the \
         active Space reader"
    );
}

/// With every source exhausted the pass leaves the model where it is and the
/// reader's own diagnostic records the failure instead of silently keeping the
/// traversal residue (ADR-0032 constraint 3).
#[test]
fn multi_display_sync_diagnoses_a_restore_with_no_readable_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    world.borrow_mut().fail_active_space = true;
    diagnostics.0.borrow_mut().clear();

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(8)),
        "no readable Space to restore leaves the model untouched"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "active Space unreadable")
            .count(),
        1,
        "the failed restore is diagnosed exactly once: {:?}",
        diagnostics.0.borrow()
    );
}

/// An unreadable Space membership is not evidence that a candidate covers the
/// pointer on the visible Space. Fail open, like an unreadable window order,
/// and diagnose once per candidate window instead of on every press.
#[test]
fn an_unreadable_candidate_space_fails_open_and_is_diagnosed_once() {
    let (mut host, world, _standins, diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.fail_spaces_for = Some(WindowId(999));
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "an unreadable candidate Space must not refuse a control the user pressed"
    );

    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in control z-order Space unreadable")
            .count()
    };
    assert_eq!(count(&diagnostics), 1, "the fail-open is diagnosed");

    host.expire_standin_control_actions();
    host.update_standin_control_hover(Point::new(10.0, 11.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 11.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 11.0)));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same candidate is diagnosed once, not on every press"
    );
}

/// A window whose CoreGraphics identity was read but whose Accessibility
/// element was not: the adapter's `facts: None` shape, which leaves every
/// AX-derived field at its default.
pub(crate) fn ax_pending(live: LiveWindow) -> LiveWindow {
    LiveWindow {
        frame: None,
        title: None,
        subrole: None,
        identifier: None,
        has_titlebar: false,
        is_movable: false,
        is_resizable: false,
        ..live
    }
}

/// ADR-0032: a Space switch leaves the arriving window facts unreadable for a
/// moment. The chain members that were already tiled must stay tiled — the
/// empty AX projection is a missing fact, not a window that says it floats.
#[test]
fn a_space_switch_with_unreadable_ax_facts_keeps_the_chain() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(43))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(7)]),
        (WindowId(43), vec![SpaceId(7)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    assert_eq!(
        host.spaces.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)]
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    host.sync_visible_spaces(true);
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The switched-back read: WindowServer already lists both windows as
    // on-screen, Accessibility has not published their facts yet.
    world.borrow_mut().windows = vec![
        ax_pending(live_window(WindowId(41))),
        ax_pending(live_window(WindowId(43))),
    ];
    host.sync_visible_spaces(true);
    assert_eq!(
        host.spaces.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)],
        "an unreadable AX read must not demote a chain member to floating"
    );
    assert_eq!(
        host.spaces
            .floating_layer_for_space(SpaceId(7))
            .map(|layer| layer.order().to_vec()),
        Some(Vec::new())
    );

    // Once the facts are readable the pass still holds the same chain.
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(43))];
    host.sync_visible_spaces(true);
    assert_eq!(
        host.spaces.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)]
    );
    assert_eq!(
        host.spaces
            .floating_layer_for_space(SpaceId(7))
            .map(|layer| layer.order().to_vec()),
        Some(Vec::new())
    );
}

#[test]
fn a_space_index_rule_moves_a_new_window_only_after_membership_readback() {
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

    // The first pass classified the window into the visible Space and
    // dispatched the platform move; nothing is committed before readback.
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(1)));
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))],
        "one platform move for the window"
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    assert!(
        rule_diagnostics(&diagnostics).is_empty(),
        "an unconfirmed move is not a decision line yet"
    );
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow defaults to false; the user keeps their Space"
    );

    // The platform now reports the target Space. Engine membership may only
    // commit from this confirmed fact.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(host.spaces.window_space(WindowId(2)), Some(SpaceId(2)));
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("space")
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the moved window is in the dump");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));
    assert_eq!(window.space_id, 2);

    // Later passes never replay the action.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}
