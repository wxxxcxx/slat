use super::*;

/// Ticket 06: when the interrupted transition's newest target cannot be
/// written (its window left every Known Space), the animation layer restores
/// the pre-animation frame instead and says which path it took. The cover
/// leaves after the restore, so nothing is left animating a window no
/// reconcile will lay out.
#[test]
fn an_unobtainable_target_restores_the_pre_animation_frame() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    let frames: Vec<(Rect, Rect)> = desktop.state().borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x + 250.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
        targets.insert(window_id, *to);
    }
    // The pre-animation frame is the rect the cover first showed.
    let origin = frames[0].0;
    // The window leaves every Known Space without a per-window fact: the
    // landing has nowhere to go, so the pre-animation frame is restored.
    host.spaces
        .remove_windows_from_space(SpaceId(1), &[WindowId(1)]);
    let writes_before = writer.writes().borrow().len();

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    let writes = writer.writes();
    let resolved = &writes.borrow()[writes_before..];
    let restore = resolved
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1))
        .expect("the interrupted window is written back");
    assert_eq!(
        restore.frame,
        Some(origin),
        "the pre-animation frame is restored: {resolved:?}"
    );
    assert!(
        !host.presentation.animated_windows().contains(&WindowId(1)),
        "the restored window no longer animates"
    );
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "the cover leaves after the restore write"
    );
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition restored its pre-animation frame"
                && event.fields.get("reason").map(String::as_str) == Some("space no longer visible")
        }),
        "the fallback path is diagnosed, not reported as a landing: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );
}

/// Ticket 06 / ticket 04 landing semantics: a refused landing is not a
/// missing target. The newest target still exists, so no rollback is written:
/// the cover stays for the reconcile convergence path and the episode is
/// diagnosed as retained, never as a landing or a restore.
#[test]
fn a_refused_landing_keeps_the_cover_and_lets_reconcile_converge() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    let frames: Vec<(Rect, Rect)> = desktop.state().borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x + 250.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
        targets.insert(window_id, *to);
    }
    // Only the window whose landing is refused; the other still lands.
    writer.reject_window(WindowId(1));
    let writes_before = writer.writes().borrow().len();

    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    host.drain_transition_completions();
    host.drain_transition_completions();

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        // The covers were presented on the leaving Space; pin their platform
        // windows there so the ADR-0024 Space-mismatch fallback does not
        // dismiss them and only the transition path under test moves them.
        state.window_spaces.insert(WindowId(1001), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(1002), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.presentation.animated_windows().contains(&WindowId(1)),
        "the refused window's timeline is dropped, not left animating"
    );
    assert!(
        standins.presented_windows().contains(&WindowId(1)),
        "the refused window's cover is retained for reconcile: {:?}",
        standins.presented_windows()
    );
    let writes = writer.writes();
    assert!(
        writes.borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(1)),
        "a refused landing writes no rollback to the pre-animation frame: {:?}",
        &writes.borrow()[writes_before..]
    );
    let events = diagnostics.events();
    let messages: Vec<_> = events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message == "window write refused"),
        "the landing refusal is an Error: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message == "transition landing retained until reconcile converges"),
        "the retained state is announced, never reported as a landing: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message
                == "layout transition landings retained until reconcile converges"),
        "the boundary drain announces the retained state too: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "layout transition restored its pre-animation frame"),
        "a refused landing must not also report a restore: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "transition pre-animation restore refused"),
        "no restore is attempted after a refused landing: {messages:?}"
    );
}

/// Ticket 06 / engineering rule 5: when the target is genuinely unavailable
/// and the pre-animation restore is refused too, the failure is diagnosed as
/// its own Error and the episode is never reported as a landing or a restore.
#[test]
fn an_unobtainable_target_with_a_refused_restore_is_diagnosed() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    let frames: Vec<(Rect, Rect)> = desktop.state().borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x + 250.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
        targets.insert(window_id, *to);
    }
    // The window leaves every Known Space: there is no target to land on, so
    // only the pre-animation restore remains — and the writer refuses it.
    host.spaces
        .remove_windows_from_space(SpaceId(1), &[WindowId(1)]);
    writer.reject_window(WindowId(1));

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !host.presentation.animated_windows().contains(&WindowId(1)),
        "the interrupted timeline never survives the resolve"
    );
    let events = diagnostics.events();
    let messages: Vec<_> = events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message == "transition pre-animation restore refused"),
        "the refused restore is its own diagnosed failure: {messages:?}"
    );
    assert!(
        messages.iter().any(
            |message| message == "layout transition landing retained until reconcile converges"
        ),
        "the unresolved state is announced: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "layout transition restored its pre-animation frame"),
        "a refused restore must not be reported as a restore: {messages:?}"
    );
}

/// Ticket 06: an application terminating has no per-window fact. The
/// reconcile stops managing its windows and the same pass drops their
/// timelines, so the dismissed covers are never re-presented by a later tick.
#[test]
fn an_application_termination_mid_animation_drops_the_timelines_with_the_window() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    let frames: Vec<(Rect, Rect)> = desktop.state().borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x + 250.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
        targets.insert(window_id, *to);
    }
    let writes_before = writer.writes().borrow().len();

    desktop.state().borrow_mut().windows.clear();
    host.on_system_event(SystemEvent::ApplicationTerminated(ProcessId(101)));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.presentation.is_idle(),
        "no timeline outlives the windows it animated: {:?}",
        host.presentation.animated_windows()
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no cover residue after the termination: {:?}",
        standins.presented_windows()
    );
    assert!(
        writer.writes().borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(1) && write.window_id != WindowId(2)),
        "no landing write is issued for a terminated application's window"
    );
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition cancelled"
                && event.fields.get("reason").map(String::as_str)
                    == Some("window no longer managed")
        }),
        "the termination cancellation is filterable: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );
}

/// Ticket 06 / ADR-0024: a transition cover is an ordinary stand-in to the
/// existing Space reconciler. If the Spool-owned window ends up on the wrong
/// Space, the same destroy-and-rebuild path dismisses and re-presents it —
/// the transition layer adds no second mechanism.
#[test]
fn a_transition_cover_walks_the_existing_space_mismatch_path() {
    let scenario = scripted_scenario(&[1, 2]);
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    let frames: Vec<(Rect, Rect)> = desktop.state().borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x + 250.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
        targets.insert(window_id, *to);
    }
    assert!(
        standins.presented_windows().contains(&WindowId(1)),
        "precondition: the transition cover is up"
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1001), vec![SpaceId(2)]);
    let events_before_reconcile = diagnostics.events().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    let events = standins.events.borrow().clone();
    let dismiss_at = events
        .iter()
        .position(|event| event.as_str() == "dismiss:1")
        .expect("the misplaced cover is dismissed through the presenter");
    assert!(
        events
            .iter()
            .skip(dismiss_at + 1)
            .any(|event| event.as_str() == "present:1"),
        "the same reconciler re-presents the cover in the expected Space"
    );
    let diagnostics_sink = diagnostics.events();
    let reported = diagnostics_sink.borrow();
    for message in [
        "stand-in Space mismatch detected",
        "stand-in Space mismatch dismissed the stand-in",
        "stand-in Space stand-in rebuilt",
    ] {
        assert!(
            reported.iter().any(|event| event.message == message),
            "the destroy-rebuild uses the stand-in-space channel: {message}"
        );
    }
    assert!(
        reported[events_before_reconcile..]
            .iter()
            .all(|event| event.message != "layout transition cancelled"),
        "the transition layer adds no second mismatch mechanism"
    );
}

/// With `layoutTransitionAnimation` off, the same swap writes instantly —
/// closing the switch is a real off, not a downgrade to another animation.
#[test]
fn a_closed_transition_switch_writes_the_swap_instantly() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "no park legs on the instant path: {writes:?}"
    );
    assert_eq!(
        writes.iter().filter(|write| write.kind.is_place()).count(),
        2
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant path"
    );
}
