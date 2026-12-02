use super::*;

#[test]
fn an_unreadable_membership_readback_defers_instead_of_failing() {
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
        Some(RuleApplication::Pending),
        "an unreadable readback is not evidence the move failed"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership stays uncommitted"
    );

    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .clear();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_platform_that_applies_membership_immediately_confirms_on_the_next_tick() {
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
    desktop.state().borrow_mut().move_applies_membership = true;
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "the dispatch tick still waits for the next reconcile's read"
    );

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_startup_window_with_unreadable_membership_resolves_against_the_visible_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        for id in [1u32, 2] {
            let mut minimized = scripted_window(id);
            minimized.is_minimized = true;
            minimized.window.is_on_screen = false;
            state.windows.push(minimized);
        }
        // The baseline cannot read where either window lives.
        state.unreadable_window_spaces.insert(WindowId(1));
        state.unreadable_window_spaces.insert(WindowId(2));
        // The platform adapter enumerates every window and leaves the Space
        // decision to the caller, so the hidden window reaches the rule
        // candidate filter instead of being dropped by display scoping.
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.rule_ledgers.decisions.contains(WindowId(1))
            && !host.rule_ledgers.decisions.contains(WindowId(2)),
        "an unreadable startup membership records no Decision"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("membershipUnreadable").map(String::as_str),
        Some("2")
    );

    // Once readable, each window resolves against the visible Space: the
    // hidden one closes as notAdopted even though it is minimized, the
    // visible one is adopted like any startup window.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.unreadable_window_spaces.clear();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers.decisions.get(WindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "neither resolution may move a window that is still minimized"
    );
}

#[test]
fn application_launch_attaches_observation_in_the_launch_batch() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4242)],
        "a launch must attach the observer before the first window exists"
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the launch still schedules the settled reconcile");
    assert!(
        mark.contains(spool_domain::DirtyReason::ApplicationLaunched),
        "registration must not replace the launch dirty mark"
    );
}

#[test]
fn application_activation_retries_observation() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(4343)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4343)],
        "activation is the retry point for a failed launch registration"
    );
}

#[test]
fn failed_application_observation_is_diagnosed_with_its_polling_fallback() {
    let observer = TestObserver::default();
    observer
        .event_failures
        .borrow_mut()
        .insert(ProcessId(4242), "AXObserverCreate failed".into());
    let (mut host, _world, diagnostics, _observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        observer,
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .find(|event| event.message == "window observation could not be established")
        .expect("a failed registration must be diagnosed");
    assert_eq!(failure.fields.get("pid").map(String::as_str), Some("4242"));
    assert_eq!(
        failure.fields.get("fallback").map(String::as_str),
        Some("sessionWindowSetPoll"),
        "the diagnostic must name how the application is still covered"
    );
}

/// RM-RECON-001: a Fixed Floating Window (no `AXSize`) must never enter the
/// Window Chain.
///
/// The probe daemon seeds its chain from a named id set before any window
/// facts are read. When that set names a non-resizable window, the old seed
/// put it in a Slot: the chain was one slot long at boot, the first layout pass
/// wrote `AXSize` to it (refused with `AXError(-25200)`), and the reconcile that
/// followed demoted it. The chain length therefore changed mid-case, which is
/// the deterministic RM-RECON-001 failure. A non-resizable window is a Floating
/// Layer member from the first read, never a chain member.
#[test]
fn a_non_resizable_window_never_enters_the_window_chain() {
    let resizable = WindowId(41);
    let fixed = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    // The active-Space reader must name the Space the display shows, or the
    // seed would build its chain somewhere the assertions never look.
    world.borrow_mut().space = SpaceId(1);
    let fixed_live = LiveWindow {
        is_resizable: false,
        ..live_window(fixed)
    };
    world.borrow_mut().windows = vec![live_window(resizable), fixed_live];
    world.borrow_mut().spaces =
        HashMap::from([(resizable, vec![SpaceId(1)]), (fixed, vec![SpaceId(1)])]);

    host.seed_restore_probe_windows(&[resizable, fixed]);

    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![resizable, fixed],
        "the seed accounts for every named window"
    );
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "only the resizable window earns a Window Chain slot"
    );
    assert_eq!(
        host.engine
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .order(),
        &[fixed],
        "a non-resizable window is a Floating Layer member"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(1))
            .unwrap()
            .ratios()
            .len(),
        0,
        "a one-slot chain has no slot ratios to grow"
    );

    // A real seeded Space is laid out next; the fixed window must receive no
    // write, and the chain must not shrink when classification reads it.
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "classification keeps the fixed window out of the chain"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("write:{}", fixed.0)),
        "a non-resizable window is never written by a layout pass"
    );
}

/// The seed's demotion needs a readable fact. A window whose AX element could
/// not be read is a missing fact, not a window saying it cannot tile
/// (ADR-0032), so the seed keeps the chain membership the fixture was built
/// around and the next readable reconcile decides.
#[test]
fn an_unreadable_seed_window_keeps_its_chain_slot() {
    let resizable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![live_window(resizable), live_window(unreadable)];
    world.borrow_mut().spaces = HashMap::from([
        (resizable, vec![SpaceId(1)]),
        (unreadable, vec![SpaceId(1)]),
    ]);
    // Every AX-derived field is a default, the shape a failed element read
    // produces.
    world.borrow_mut().ax_facts_missing.insert(unreadable);

    host.seed_restore_probe_windows(&[resizable, unreadable]);

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable, unreadable],
        "a seed cannot demote a window on a missing read"
    );
}
