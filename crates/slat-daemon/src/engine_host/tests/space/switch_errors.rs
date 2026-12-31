//! Space switch refusals and unreadable display/Space inventories.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn unreadable_displays_hide_every_space_backdrop_without_writing() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().fail_displays = true;
    let writes_before = world.borrow().writes;

    host.present_backdrop();

    let world = world.borrow();
    assert_eq!(
        world.backdrop.last(),
        Some(&None),
        "an unreadable display inventory must hide every retained backdrop window"
    );
    assert_eq!(world.backdrop_spaces.last(), Some(&None));
    assert_eq!(
        world.writes, writes_before,
        "presenting a backdrop must never write a real window"
    );
}

/// Repeated clicks the Space guard refuses because the hit stand-in belongs to
/// another Space are ordinary use, not failures. One pointer-Space episode
/// produces one aggregated `Notice` carrying the count; the episode ends when
/// the pointer's Space changes, so a new Space entry starts a new line.
#[test]
fn repeated_pointer_space_refusals_collapse_into_one_notice_per_space_entry() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The visible Space (#7) is not where the stand-in's window lives.
    host.spaces.ensure_space(SpaceId(8));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    let baseline = diagnostics.0.borrow().len();

    for _ in 0..3 {
        click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        baseline,
        "three refusals in one Space entry must not write three lines: {:?}",
        &diagnostics.0.borrow()[baseline..]
    );

    // Leaving the pointer's Space ends the episode.
    world.borrow_mut().space = SpaceId(0);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow()[baseline..].to_vec();
    let refusals = events
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(
        refusals[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Notice
    );
    assert_eq!(
        refusals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("7"),
        "the line names the Space the click happened in"
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("3"),
        "the single line carries how many refusals it absorbed"
    );
    assert!(
        !events.iter().any(|event| event.level
            == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.message.contains("Space boundary")),
        "an expected cross-Space click is never an Error: {events:?}"
    );

    // A new Space entry starts a new episode rather than reviving the old one.
    let baseline = diagnostics.0.borrow().len();
    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let refusals = diagnostics.0.borrow()[baseline..]
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("1")
    );
}

/// A guard that cannot read the Space cannot decide the click is expected, so
/// that case stays an `Error`: it is the anomaly the aggregation must not hide.
#[test]
fn an_unreadable_pointer_space_guard_still_reports_an_error() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(
        refusals[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Error
    );
    assert!(
        !events
            .iter()
            .any(|event| event.message == "pointer click refused across a Space boundary"),
        "an unreadable membership is not the expected cross-Space click: {events:?}"
    );
}

/// The same rule when no Space is readable at all: still unreadable, still an
/// `Error`.
#[test]
fn an_unreadable_pointer_space_still_reports_an_error() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world, diagnostics) = host_with_stand_in_click_target_and_diagnostics(
        Rect::new(0.0, 25.0, 500.0, 750.0),
        Some(vec![display]),
    );
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(
        refusals[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Error
    );
}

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
            host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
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
        assert_eq!(
            failure.level,
            slat_platform_api::legacy::DiagnosticLevel::Error
        );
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
    // A move command resolves its source window from the system focus.
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Unsupported
    );
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        before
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
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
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
    host.update_standin_control_hover(close_control_center());
    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same candidate is diagnosed once, not on every press"
    );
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
        vec![LogicalWindowId(41), LogicalWindowId(43)]
    );

    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    host.sync_visible_spaces(true);
    assert_eq!(
        host.switch_space_target(slat_platform_api::legacy::SpaceTarget::Id(SpaceId(7))),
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
        vec![LogicalWindowId(41), LogicalWindowId(43)],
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
        vec![LogicalWindowId(41), LogicalWindowId(43)]
    );
    assert_eq!(
        host.spaces
            .floating_layer_for_space(SpaceId(7))
            .map(|layer| layer.order().to_vec()),
        Some(Vec::new())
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

#[test]
fn an_unreadable_display_space_inventory_defers_the_index_resolution() {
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
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred),
        "an unreadable Space inventory is not an out-of-range index"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("no readable Space inventory")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );

    // Once the inventory is readable the same decision applies.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
}

#[test]
fn an_unreadable_space_id_inventory_defers_and_a_readable_absence_fails() {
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
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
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
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    let decision = host.rule_ledgers.decisions.get(LogicalWindowId(2)).unwrap();
    assert_eq!(decision.application(), Some(RuleApplication::Deferred));
    assert!(
        decision
            .detail()
            .is_some_and(|detail| detail.contains("unreadable")),
        "{:?}",
        decision.detail()
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // A readable inventory that lists neither Space #9 is a real absence.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(LogicalWindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("does not exist")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
}
