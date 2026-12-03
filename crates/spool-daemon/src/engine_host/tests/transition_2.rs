use super::*;

/// A landing write refusal keeps the cover up with both diagnostics and the
/// remembered effect untouched; the next Manual Reconcile converges with one
/// placement and the cover leaves (ticket 04 semantics, ticket 02 path).
/// The flight is seeded through the real presentation decision: the amended
/// accommodation predicate (ADR-0044 §1, item #138) routes only targets
/// violating the window's own limits to the park path, so the mid-flight
/// state is staged, not pass-produced.
#[test]
fn a_refused_transition_landing_keeps_the_cover_and_reconcile_converges() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    let from = desktop_state.borrow().windows[0].frame.unwrap();
    // The flight's target is the window's real layout slot, so the
    // reconcile retry that converges the refused landing writes the same
    // frame the flight would have landed.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let to = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == WindowId(1))
                .map(|_| *frame)
        })
        .expect("window 1 keeps its slot");
    // The cover a real begin presents, at the live rect.
    standins
        .inner
        .present(WindowId(1), from, StandInContent::Snapshot(None));
    seed_stand_in_flight(&mut host, WindowId(1), from, to);

    let targets = BTreeMap::from([(WindowId(1), to)]);

    writer.reject_window(WindowId(1));
    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    standins.complete(&[WindowId(1)]);
    host.drain_transition_completions();
    host.drain_transition_completions();

    assert!(
        standins.presented_windows().contains(&WindowId(1)),
        "the refused window's cover is retained"
    );
    let messages: Vec<String> = host
        .diagnostics
        .events()
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages.iter().any(|m| m == "window write refused"),
        "the refusal is diagnosed: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m == "layout transition landings retained until reconcile converges"),
        "the retained cover is announced, never silent: {messages:?}"
    );

    // The refusal left the real window at its pre-flight live frame; drift it
    // off the slot so the converging reconcile has a write to retry.
    {
        let state_ref = desktop_state.borrow_mut();
        let mut state = state_ref;
        let live = state
            .windows
            .iter_mut()
            .find(|live| live.id() == WindowId(1))
            .expect("window 1 exists");
        live.frame = Some(Rect::new(
            to.origin.x + 60.0,
            to.origin.y,
            to.size.width,
            to.size.height,
        ));
    }
    writer.clear_rejection();
    let writes_before = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    let writes = writer.writes();
    let retries = &writes.borrow()[writes_before..];
    let retry = retries
        .iter()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .unwrap_or_else(|| {
            panic!("the refused window's landing is retried by reconcile: {retries:?}")
        });
    assert_eq!(retry.frame, Some(targets[&WindowId(1)]));
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "the cover leaves once reconcile converges"
    );
    let live = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == WindowId(1))
        .unwrap()
        .frame
        .unwrap();
    assert_eq!(live, targets[&WindowId(1)]);
}

/// Ticket 06: a window the application closes mid-animation loses its
/// timeline the moment the fact arrives. No further frame is presented for
/// it and the landing tick never writes it; the cover is left to the existing
/// reconcile convergence path, which dismisses it once the window is gone.
/// The flight is seeded through the real presentation decision (the amended
/// predicate routes only limit-violating targets to the park path).
#[test]
fn a_window_that_vanishes_mid_animation_cancels_the_timeline_without_a_landing() {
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
    let from = {
        let state = desktop.state();
        let frame = state.borrow().windows[0].frame.unwrap();
        frame
    };
    let to = Rect::new(
        from.origin.x + 250.0,
        from.origin.y,
        from.size.width,
        from.size.height,
    );
    standins.present(WindowId(1), from, StandInContent::Snapshot(None));
    seed_stand_in_flight(&mut host, WindowId(1), from, to);
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1)]),
        "precondition: the seeded flight runs"
    );
    assert_eq!(
        standins.presented_windows().len(),
        1,
        "precondition: the cover is up"
    );

    let writes_before = writer.writes().borrow().len();
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    assert!(
        !host.presentation.animated_windows().contains(&WindowId(1)),
        "the vanished window's timeline is cancelled immediately"
    );
    assert!(
        host.presentation.animated_windows().is_empty(),
        "no other flight survives this one-window episode"
    );
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition cancelled"
                && event.fields.get("reason").map(String::as_str) == Some("window vanished")
        }),
        "the cancellation is filterable by message and reason: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );

    // The landing tick that would have written the vanished window must not.
    host.drain_transition_completions();
    let writes = writer.writes();
    assert!(
        writes.borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(1)),
        "no landing write is issued for a window that is gone: {:?}",
        &writes.borrow()[writes_before..]
    );

    // The reconcile observes the closed window through its ordinary
    // membership path and the existing convergence path dismisses the cover.
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "no cover residue after the reconcile: {:?}",
        standins.presented_windows()
    );
}

/// Ticket 06: a window minimized mid-animation loses its timeline at the
/// fact, exactly like a vanished one. No further frame is presented and no
/// landing is written; the cover is left mid-frame on purpose for the
/// existing reconcile convergence path, which removes the minimized window
/// from management and dismisses it — no mid-frame residue survives.
/// The flight is seeded through the real presentation decision.
#[test]
fn a_window_minimized_mid_animation_cancels_the_timeline_and_leaves_no_cover() {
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
    let from = desktop.state().borrow().windows[0].frame.unwrap();
    let to = Rect::new(
        from.origin.x + 250.0,
        from.origin.y,
        from.size.width,
        from.size.height,
    );
    standins.present(WindowId(1), from, StandInContent::Snapshot(None));
    seed_stand_in_flight(&mut host, WindowId(1), from, to);
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1)]),
        "precondition: the seeded flight runs"
    );
    let writes_before = writer.writes().borrow().len();

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(1))
        .expect("window 1 exists")
        .is_minimized = true;
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));

    assert!(
        !host.presentation.animated_windows().contains(&WindowId(1)),
        "the minimized window's timeline is cancelled immediately"
    );
    assert!(
        host.presentation.animated_windows().is_empty(),
        "no other flight survives this one-window episode"
    );
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition cancelled"
                && event.fields.get("reason").map(String::as_str) == Some("window minimized")
        }),
        "the cancellation is filterable by message and reason: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );

    // The landing tick never writes the minimized window.
    host.drain_transition_completions();
    let writes = writer.writes();
    assert!(
        writes.borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(1)),
        "no landing write is issued for a minimized window: {:?}",
        &writes.borrow()[writes_before..]
    );

    // The reconcile removes the minimized window from management and the
    // existing convergence path dismisses the mid-frame cover.
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !host.spaces.tiling_window_ids().contains(&WindowId(1)),
        "a minimized window is no longer laid out"
    );
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "no mid-frame cover residue after the reconcile: {:?}",
        standins.presented_windows()
    );
}

/// Ticket 06: a display topology change extends the same cancel semantics to
/// transitions — a Space the surviving displays no longer show is resolved
/// (newest target, ADR-0032) instead of animating off screen. The flight is
/// seeded through the real presentation decision (the amended predicate
/// routes only limit-violating targets to the park path).
#[test]
fn a_display_change_resolves_transitions_on_the_display_that_left() {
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

    // Model unplugging the active display: its Space disappears from the
    // inventory while the surviving display shows another Space.
    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        let mut surviving = state.displays[0].clone();
        surviving.id = DisplayId("surviving-display".into());
        surviving.current_space = Some(SpaceId(2));
        surviving.is_active = true;
        state.displays = vec![surviving];
        state.current_space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::DisplaysChanged);

    host.sync_windows(spool_domain::PassOrigin::DisplayReflow);

    assert!(
        host.presentation.is_idle(),
        "the removed display's transitions do not outlive it"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no cover residue after the display change"
    );
    let writes = writer.writes();
    let last_write = |window_id: WindowId| {
        writes
            .borrow()
            .iter()
            .rev()
            .find(|write| write.window_id == window_id)
            .cloned()
    };
    for window_id in [WindowId(1), WindowId(2)] {
        let write = last_write(window_id).expect("the interrupted window is resolved");
        assert_eq!(
            write.frame,
            Some(targets[&window_id]),
            "the newest target lands before the animation is dropped"
        );
    }
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition landed at its newest target"
                && event.fields.get("reason").map(String::as_str) == Some("space no longer visible")
        }),
        "the display-change resolve is diagnosed: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );
}

/// Ticket 06: a native fullscreen Space is still visible, so a transition
/// whose window lives there must not be resolved as if the Space had left.
/// The interrupt check uses the full Visible set, not the Owned subset; a
/// fullscreen Space is never written to, so this pass issues no off-Space
/// landing write at all. The flights are seeded through the real
/// presentation decision (the amended predicate routes only limit-violating
/// targets to the park path).
#[test]
fn a_fullscreen_space_does_not_interrupt_its_animating_windows() {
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
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins.present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, window_id, *from, *to);
    }
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1), WindowId(2)]),
        "precondition: both seeded flights run"
    );
    let writes_before = writer.writes().borrow().len();

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        // The display now shows the same Space as a native fullscreen Space:
        // it is Visible, but Spool does not own it.
        state.displays[0].spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::FullscreenApp,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            },
        ]);
        state.displays[0].current_space = Some(SpaceId(1));
        state.current_space = SpaceId(1);
    }
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        writer.writes().borrow()[writes_before..].is_empty(),
        "the transition layer never writes into a fullscreen Space: {:?}",
        &writer.writes().borrow()[writes_before..]
    );
    let events = diagnostics.events();
    let messages: Vec<_> = events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        !messages
            .iter()
            .any(|message| message == "layout transition landed at its newest target"),
        "a visible fullscreen Space is not an interruption: {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "layout transition restored its pre-animation frame"),
        "no restore is issued for a visible fullscreen Space: {messages:?}"
    );
    // The Space is visible, so the transitions keep animating: neither the
    // landing nor the restore path may run for them.
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1), WindowId(2)]),
        "a visible fullscreen Space keeps its transitions animating"
    );
}
