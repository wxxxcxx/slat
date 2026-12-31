//! Reconcile passes that arrive before, during and after a running flight.

use super::super::*;
use crate::test_support_ids::legacy_logical_to_surface;
use slat_platform_api::legacy::LogicalWindowId;

/// The keyboard swap under the ADR-0044 2026-12-03 Amendment (item #138):
/// both swapped windows' targets hold each window's own size limits, so the
/// accommodation predicate answers 放得下 for both and each takes the
/// direct-write path — one ordinary write with animation intent per window,
/// the system tweens the frame, no stand-in ever appears, no park, no
/// flight (the owner's two-ghostty exchange).
#[test]
fn keyboard_swap_direct_writes_both_windows_with_system_tweens() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    // Begin: one direct write per changed window with animation intent —
    // the write itself carries the system-tween seam; nothing parks, no
    // cover presents, and no flight is issued (ADR-0044 §1 amendment).
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(
        places.len(),
        0,
        "the pass defers the animated targets to the timeline: {writes:?}"
    );
    assert_eq!(
        host.active_stand_in_flight_windows().len(),
        2,
        "both changed windows run the frame timeline"
    );
    settle_frame_animations(&mut host);
    let landed_writes = writer.writes().borrow().clone();
    for window_id in [WindowId(1), WindowId(2)] {
        assert!(
            landed_writes
                .iter()
                .any(|write| write.window_id == window_id && write.kind.is_place()),
            "the timeline writes the swapped window {window_id:?}"
        );
    }
    assert!(
        writes.iter().any(|write| write.kind.is_park()),
        "the swap parks behind Transition covers: {writes:?}"
    );
    assert!(
        !recording.presentations.borrow().is_empty(),
        "Transition covers present for the swapped windows"
    );
    assert_eq!(
        standins.flights().len(),
        2,
        "two stand-in flights carry the swap"
    );
    assert!(
        host.presentation.is_idle(),
        "the swap flights converge after their landings"
    );

    // The post-swap container frames: where the writes land.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }

    settle_frame_animations(&mut host);
    let landed_writes = writer.writes().borrow().clone();
    for (window_id, target) in &targets {
        let place = landed_writes
            .iter()
            .rev()
            .find(|write| {
                write.window_id == legacy_logical_to_surface(*window_id) && write.kind.is_place()
            })
            .expect("the timeline wrote the changed window");
        assert_eq!(
            place.frame,
            Some(*target),
            "the timeline carries the post-swap container frame"
        );
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(*window_id))
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, *target, "the real window sits at its target");
    }
    assert!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::Transition)
            .is_empty(),
        "the suppression set stays empty without a parked window"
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
/// Space membership is still reconciled as before. The flight is seeded
/// through the real presentation decision (`seed_stand_in_flight`): the
/// amended predicate routes only violating targets to the park path, so a
/// mid-flight state is staged, not pass-produced.
#[test]
fn a_reconcile_mid_transition_does_not_rewrite_the_animating_cover() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));
    let from = desktop_state.borrow().windows[0].frame.unwrap();
    let to = Rect::new(
        from.origin.x.max(60.0) - 60.0,
        from.origin.y,
        from.size.width,
        from.size.height,
    );
    // The cover a real begin presents, at the live rect.
    seed_stand_in_flight(&mut host, &writer, &mut standins, WindowId(1), from, to);
    let presentations_at_start = standins.inner.presentations.borrow().len();
    assert_eq!(presentations_at_start, 1, "the cover is up");
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1)]),
        "precondition: the seeded flight runs"
    );

    // Mid-flight the covers belong to the AppKit animation: the boundary
    // advances nothing until the completion callbacks arrive (ADR-0044 §3).
    host.drain_transition_completions();
    let before_reconcile = standins.inner.presentations.borrow().len();

    // The reconcile that consumed the park's Dirty Mark: the stand-in Space
    // reconciler walks every presented stand-in, transition covers included.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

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
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    // The timeline writes the swapped frames; then the stand-in landings
    // fire between loop boundaries, one window per call (ADR-0044 §3).
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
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
    host.standins
        .present(LogicalWindowId(1), landed, StandInContent::Snapshot(None));
    let before_reconcile = recording.presentations.borrow().len();
    recording.frames.borrow_mut().insert(
        LogicalWindowId(1),
        DomainRect::new(
            landed.origin.x,
            landed.origin.y,
            landed.size.width + 40.0,
            landed.size.height + 40.0,
        ),
    );

    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    let presentations = recording.presentations.borrow();
    assert_eq!(
        presentations.len(),
        before_reconcile + 1,
        "the landed window's stand-in converges again: {:?}",
        &presentations[before_reconcile..]
    );
    assert_eq!(
        presentations[before_reconcile].0,
        LogicalWindowId(1),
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
/// The flights are seeded through the real presentation decision.
#[test]
fn a_reconcile_mid_transition_reports_the_rect_exemption_once_per_episode() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let diagnostics = scenario.diagnostics.clone();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));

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

    // One flying window per episode, seeded through the real decision body.
    // The target shifts the origin left by 60pt (in-screen: the right leaf's
    // slot nearly touches the display edge, and the on-screen gate requires
    // full containment).
    let frames: Vec<(Rect, Rect)> = {
        let state = desktop_state.borrow();
        state.windows[..2]
            .iter()
            .map(|live| {
                let from = live.frame.unwrap();
                (
                    from,
                    Rect::new(
                        from.origin.x.max(60.0) - 60.0,
                        from.origin.y,
                        from.size.width,
                        from.size.height,
                    ),
                )
            })
            .collect()
    };
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, *from, *to);
    }
    host.drain_transition_completions();

    // The reconcile that consumes the park's Dirty Mark exempts both animating
    // covers from rect convergence and says so once per window.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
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
        assert_eq!(
            event.level,
            slat_platform_api::legacy::DiagnosticLevel::Notice
        );
    }

    // Still mid-transition: the exemption keeps repeating internally, but the
    // diagnostic does not flood a per-tick reconcile.
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        exemptions().len(),
        2,
        "the exemption is announced once per episode, not once per reconcile"
    );

    // The completion callbacks end the flight; the engine loop emits the
    // landings serially, one window per boundary (ADR-0044 §3), and the
    // landing itself is no exemption: the per-window mark is dropped.
    settle_frame_animations(&mut host);
    host.drain_transition_completions();
    host.drain_transition_completions();
    assert!(host.presentation.is_idle());
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(exemptions().len(), 2, "the landing is not an exemption");

    // A second transition is a new episode: the same windows announce again.
    // The first episode parked the real windows offscreen; write them back
    // on-screen first, exactly what a real episode's landing leaves behind.
    for (index, (from, _)) in frames.iter().enumerate() {
        writer
            .write(WindowId(index as u32 + 1), WriteIntent::place(*from, false))
            .expect("the between-episodes write is accepted");
    }
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, *from, *to);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        exemptions().len(),
        4,
        "a later animation episode reports its own exemption"
    );
}
