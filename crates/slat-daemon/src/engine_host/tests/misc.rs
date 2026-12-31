use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// Item #131 Fix C's chain-membership scope: a window that was never a
/// tiling member (unknown to the chain, e.g. adopted-and-demoted) leaves no
/// deferred mark either — the chain did not shrink, so no survivor reflows.
#[test]
fn a_removal_of_a_window_outside_the_chain_defers_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    // Window 3 is adopted into the engine's roster but demoted to the
    // Floating Layer by a rule override: it occupies no chain slot. The
    // override needs one reconcile pass to move it out of the chain.
    desktop_state.borrow_mut().windows.push(scripted_window(3));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_tick();
    host.spaces
        .set_rule_class_override(LogicalWindowId(3), WindowClass::Floating);
    host.on_window_fact(WindowFactChange::Vanished(WindowId(3)));
    host.on_tick();
    assert!(
        !current_view(&host.spaces)
            .window_chain()
            .contains(LogicalWindowId(3)),
        "precondition: the demoted window holds no chain slot"
    );
    // The demotion pass itself shrank the chain (3 was a chain member when
    // the override landed) and began a survivor timeline; let it land so the
    // observations below are the departure's, not the demotion's.
    host.drain_transition_completions();
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(3));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(999)));
    host.on_tick();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a non-chain departure reflows no survivor and marks nothing"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no cover for a non-chain departure: {:?}",
        standins.presentations.borrow()
    );
}

/// Two passes over an unchanged owner must not move the window between chains
/// or write its geometry again.
#[test]
fn a_stable_owner_keeps_its_chain_and_geometry_across_passes() {
    let stable = WindowId(47);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], stable);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(stable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    host.start();
    let writes_after_start = world.borrow().writes;
    let frame_after_start = world.borrow().frames[&stable];

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        host.spaces.window_space(legacy_surface_to_logical(stable)),
        Some(SpaceId(2)),
        "a stable owner never flips between the two Visible Spaces"
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<LogicalWindowId>::new()
    );
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "two more passes write nothing"
    );
    assert_eq!(world.borrow().frames[&stable], frame_after_start);
}

#[test]
fn a_permanently_clamped_window_stops_being_rewritten_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x - 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    // Each iteration feeds a fresh `Moved` fact through the external-fact seam
    // so the engine keeps reconciling against the clamped frame.
    for _ in 0..12 {
        host.on_window_fact(slat_platform_api::legacy::WindowFactChange::Moved(
            WindowId(1),
        ));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    for _ in 0..5 {
        host.on_window_fact(slat_platform_api::legacy::WindowFactChange::Moved(
            WindowId(1),
        ));
        host.on_tick();
    }

    assert_eq!(
        world.borrow().writes,
        writes_at_rest,
        "a settled clamp must not keep rewriting the same target"
    );
    let events = diagnostics.0.borrow();
    let terminals = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        terminals.len(),
        1,
        "the give-up is one terminal line, not one per pass: {events:?}"
    );
    assert_eq!(
        terminals[0].fields.get("giveUpReason").map(String::as_str),
        Some("application-clamped")
    );
    assert_eq!(
        terminals[0].fields.get("retryDecision").map(String::as_str),
        Some("stop")
    );
    assert_eq!(
        terminals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    let retries = events
        .iter()
        .filter(|event| event.message == "window frame not as requested on consecutive passes")
        .map(|event| {
            event
                .fields
                .get("retryStreak")
                .and_then(|streak| streak.parse::<usize>().ok())
                .expect("every retry names its streak")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        retries,
        (1..4).collect::<Vec<_>>(),
        "the streak is bounded by CLAMPED_RETRY_LIMIT and never reaches the 54 seen on the real machine"
    );
    assert!(
        events
            .iter()
            .filter(|event| event.message.contains("frame"))
            .all(
                |event| event.message != "window frame stays clamped after repeated writes"
                    || event.fields.get("retryDecision").map(String::as_str) == Some("stop")
            ),
        "no retry line follows the terminal one"
    );
}

/// macOS 27 cannot answer `AXMinSize` / `AXMaxSize`, so every layout pass
/// would otherwise re-learn the same missing source. The platform adapter
/// probes once; the engine records that conclusion once, not once per
/// reconcile.
#[test]
fn a_missing_accessibility_size_limit_source_is_diagnosed_once() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    world.borrow_mut().window_limits_availability =
        slat_platform_api::legacy::WindowLimitsAvailability::WindowServerOnly;
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the missing AX source is diagnosed");

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "later reconciles must not repeat the one-time capability line"
    );
}

/// A fake adapter that has not probed must not claim a source, and a host
/// where Accessibility does answer keeps the diagnostic off.
#[test]
fn an_unprobed_or_answering_accessibility_source_is_not_diagnosed() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    world.borrow_mut().window_limits_availability =
        slat_platform_api::legacy::WindowLimitsAvailability::Unknown;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        0,
        "an unprobed source is not a finding"
    );

    world.borrow_mut().window_limits_availability =
        slat_platform_api::legacy::WindowLimitsAvailability::Accessibility;
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        0,
        "an answering Accessibility source leaves the WindowServer as the secondary source"
    );
}
