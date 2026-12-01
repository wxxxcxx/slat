use super::*;

/// The AppKit-native keyboard-swap tracer bullet (ADR-0044, ticket 01):
/// every changed window is covered at its live rect, parks once, hands its
/// motion to exactly one AppKit animation call (origin and size interpolated
/// together, zero Spool-drawn frames), and lands in two legs exactly once —
/// resize at the offscreen anchor, then one placement — after the platform's
/// completion callback registers the landing between loop boundaries. The
/// covers leave after the write lands (ADR-0021).
#[test]
fn keyboard_swap_animates_changed_windows_through_standins_and_lands_once() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    // The pre-swap live frames: what the covers start at.
    let pre_swap_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    host.engine.set_focused_window(Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    // Begin: cover first at the live rect, then exactly one park per window,
    // and no real target write while the AppKit flights run.
    let writes = writer.writes().borrow().clone();
    let parks: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Park)
        .collect();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(parks.len(), 2, "each changed window parks once: {writes:?}");
    assert!(places.is_empty(), "the real write is deferred: {writes:?}");
    assert_eq!(
        recording.presentations.borrow().len(),
        2,
        "each changed window is covered"
    );
    for (window_id, rect, _) in recording.presentations.borrow().iter() {
        assert_eq!(
            rect, &pre_swap_frames[window_id],
            "the cover starts at the live rect"
        );
    }
    // The flying set owns the ResizeRequest suppression.
    assert_eq!(
        recording
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap(),
        BTreeSet::from([WindowId(1), WindowId(2)])
    );

    // Post-swap container frames: where the flights end.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }

    // The flight: one AppKit animation call per window toward the whole
    // post-swap container frame. Spool writes once; AppKit interpolates.
    let flights = standins.flights().clone();
    assert_eq!(flights.len(), 2, "one animation call per changed window");
    for (window_id, rect, _) in &flights {
        assert_eq!(
            rect, &targets[window_id],
            "the flight targets the post-swap container frame"
        );
    }
    assert_eq!(
        recording.presentations.borrow().len(),
        2,
        "no per-frame presents: the intermediate motion is AppKit's"
    );

    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one write burst per boundary (ADR-0044 §3).
    standins.complete(&[WindowId(1), WindowId(2)]);
    host.drain_transition_completions();
    host.drain_transition_completions();

    // Finish: exactly one two-leg landing per window, then the covers leave.
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        2,
        "the landing writes each target exactly once: {writes:?}"
    );
    for place in &places {
        assert_eq!(place.frame, Some(targets[&place.window_id]));
    }
    let total_parks = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Park)
        .count();
    assert_eq!(
        total_parks, 4,
        "two begin parks plus two landing resize legs, never more: {writes:?}"
    );
    for (window_id, target) in &targets {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == *window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, *target, "the real window sits at its target");
    }
    assert!(
        recording.presented_windows().is_empty(),
        "the covers leave after the write lands (ADR-0021)"
    );
    assert!(
        recording
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap()
            .is_empty(),
        "the suppression is restored when the flights finish"
    );
}

/// #120 (`defect-standin-rect-rewrite`): a reconcile that runs while a layout
/// transition is still in flight must not let the stand-in rect convergence
/// rewrite the animating cover. The transition cover is not a Snapshot Proxy:
/// its rect deliberately diverges from Layout Memory, which stays frozen at
/// the pre-transition frame until the landing records the target.
/// `check_standin_rect` used to compare the moving cover against that stale
/// remembered rect and present the cover back at its pre-transition frame — the
/// mid-timeline bounce the real machine logged at ~104ms of a 161ms timeline.
/// The rect of an animating cover belongs to the timeline until landing; its
/// Space membership is still reconciled as before.
#[test]
fn a_reconcile_mid_transition_does_not_rewrite_the_animating_cover() {
    let scenario = scripted_scenario(&[1, 2]);
    let recording = RecordingEngineStandIns::default();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let presentations_at_start = standins.inner.presentations.borrow().len();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let begin: Vec<_> = standins.inner.presentations.borrow()[presentations_at_start..].to_vec();
    assert_eq!(begin.len(), 2, "each changed window is covered at begin");

    // Mid-flight the covers belong to the AppKit animation: the boundary
    // advances nothing until the completion callbacks arrive (ADR-0044 §3).
    host.drain_transition_completions();
    let before_reconcile = standins.inner.presentations.borrow().len();

    // The reconcile that consumed the park's Dirty Mark: the stand-in Space
    // reconciler walks every presented stand-in, transition covers included.
    host.sync_windows(spool_domain::PassOrigin::Background);

    let presentations = standins.inner.presentations.borrow();
    assert_eq!(
        presentations.len(),
        before_reconcile,
        "an active transition's cover is not a rect-mismatch target, \
         but a pre-transition frame was presented: {:?}",
        &presentations[before_reconcile..]
    );
}

/// The control for the same defect: the animating-window exemption is scoped
/// to the animation, not a permanent opt-out. Once the landing records the
/// target and the timeline is idle, a presented stand-in is a rect-convergence
/// target again — the next reconcile rewrites a frame the platform clamped
/// outside the tolerance back onto the landed layout rect.
#[test]
fn a_reconcile_after_landing_converges_a_drifted_standin_again() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    standins.complete(&[WindowId(1), WindowId(2)]);
    host.drain_transition_completions();
    host.drain_transition_completions();
    assert!(
        host.presentation.is_idle(),
        "the landing ends the animation: {:?}",
        host.presentation.animated_windows()
    );
    assert!(
        standins.presented_windows().is_empty(),
        "the landing dismisses the transition covers: {:?}",
        standins.presented_windows()
    );

    // The landed window is covered again by an ordinary stand-in (as a
    // Snapshot Proxy would be), then the platform clamps that frame.
    let landed = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == WindowId(1))
        .unwrap()
        .frame
        .unwrap();
    standins.present(WindowId(1), landed, StandInContent::Snapshot(None));
    let before_reconcile = recording.presentations.borrow().len();
    recording.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            landed.origin.x,
            landed.origin.y,
            landed.size.width + 40.0,
            landed.size.height + 40.0,
        ),
    );

    host.sync_windows(spool_domain::PassOrigin::Background);

    let presentations = recording.presentations.borrow();
    assert_eq!(
        presentations.len(),
        before_reconcile + 1,
        "the landed window's stand-in converges again: {:?}",
        &presentations[before_reconcile..]
    );
    assert_eq!(
        presentations[before_reconcile].0,
        WindowId(1),
        "the rewrite names the drifted stand-in's window"
    );
    assert_eq!(
        presentations[before_reconcile].1, landed,
        "the rewrite uses the rect the landing recorded in Layout Memory"
    );
}

/// #120 / spec.md "抑制记诊断，不静默": skipping rect convergence for an
/// animating cover is a deliberate suppression, so it is announced in the same
/// shape as the transition and drag suppression diagnostics (one `Notice` with
/// `windows` and `reason`). The announcement is episode-scoped: a second
/// reconcile mid-transition does not repeat it, and after the landing clears
/// the animation the mark is dropped so the next transition announces again.
#[test]
fn a_reconcile_mid_transition_reports_the_rect_exemption_once_per_episode() {
    let scenario = scripted_scenario(&[1, 2]);
    let diagnostics = scenario.diagnostics.clone();
    let recording = RecordingEngineStandIns::default();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let exemptions = || {
        diagnostics
            .events()
            .borrow()
            .iter()
            .filter(|event| {
                event.message == "stand-in rect convergence exempted during a layout transition"
            })
            .cloned()
            .collect::<Vec<_>>()
    };

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    host.drain_transition_completions();

    // The reconcile that consumes the park's Dirty Mark exempts both animating
    // covers from rect convergence and says so once per window.
    host.sync_windows(spool_domain::PassOrigin::Background);
    let first_pass = exemptions();
    assert_eq!(
        first_pass.len(),
        2,
        "one exemption Notice per flying window: {:?}",
        first_pass
    );
    let mut exempted = first_pass
        .iter()
        .filter_map(|event| event.fields.get("windows").cloned())
        .collect::<Vec<_>>();
    exempted.sort();
    assert_eq!(exempted, vec!["1".to_owned(), "2".to_owned()]);
    for event in &first_pass {
        assert_eq!(
            event.fields.get("reason").map(String::as_str),
            Some("the AppKit animation owns the animating cover's rect until landing"),
            "the exemption is filterable by reason"
        );
        assert_eq!(event.level, spool_domain::DiagnosticLevel::Notice);
    }

    // Still mid-transition: the exemption keeps repeating internally, but the
    // diagnostic does not flood a per-tick reconcile.
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        exemptions().len(),
        2,
        "the exemption is announced once per episode, not once per reconcile"
    );

    // The completion callbacks end the flight; the engine loop emits the
    // landings serially, one window per boundary (ADR-0044 §3), and the
    // landing itself is no exemption: the per-window mark is dropped.
    standins.complete(&[WindowId(1), WindowId(2)]);
    host.drain_transition_completions();
    host.drain_transition_completions();
    assert!(host.presentation.is_idle());
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(exemptions().len(), 2, "the landing is not an exemption");

    // A second transition is a new episode: the same windows announce again.
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        exemptions().len(),
        4,
        "a later animation episode reports its own exemption"
    );
}
