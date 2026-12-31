//! Parked flights, cancellations, refused landings and their terminal states.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// The live frame and in-screen flight target for the first two managed
/// windows — the seed input. The target shifts each slot origin left 60pt
/// (the on-screen gate requires full containment).
pub(crate) fn seeded_flight_frames(desktop: &ScriptedDesktop) -> Vec<(Rect, Rect)> {
    desktop.state().borrow().windows[..2]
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
}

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
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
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
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    let from = desktop_state.borrow().windows[0].frame.unwrap();
    // The flight's target is the window's real layout slot, so the
    // reconcile retry that converges the refused landing writes the same
    // frame the flight would have landed.
    let to = current_layout_targets(&host)[&LogicalWindowId(1)];
    seed_stand_in_flight(&mut host, &writer, &mut standins, WindowId(1), from, to);

    let targets = BTreeMap::from([(WindowId(1), to)]);

    writer.reject_window(WindowId(1));
    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    settle_frame_animations(&mut host);
    host.drain_transition_completions();
    host.drain_transition_completions();

    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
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

    // Drift the real window off its slot: the converging reconcile then has
    // a write to retry (the landing was refused, the cover retained).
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
    let _ = writes_before;
    // The correction runs the frame timeline; settle it so the landing is
    // visible in the write list and on the live frame.
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let retry = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .unwrap_or_else(|| {
            panic!("the refused window's landing is retried by reconcile: {landed:?}")
        });
    assert_eq!(retry.frame, Some(targets[&WindowId(1)]));
    assert!(
        !standins.presented_windows().contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let from = desktop.state().borrow().windows[0].frame.unwrap();
    let to = Rect::new(
        from.origin.x.max(60.0) - 60.0,
        from.origin.y,
        from.size.width,
        from.size.height,
    );
    seed_stand_in_flight(&mut host, &writer, &mut standins, WindowId(1), from, to);
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1)]),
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
        !host
            .presentation
            .animated_windows()
            .contains(&LogicalWindowId(1)),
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
        !standins.presented_windows().contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let from = desktop.state().borrow().windows[0].frame.unwrap();
    let to = Rect::new(
        from.origin.x.max(60.0) - 60.0,
        from.origin.y,
        from.size.width,
        from.size.height,
    );
    seed_stand_in_flight(&mut host, &writer, &mut standins, WindowId(1), from, to);
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1)]),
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
        !host
            .presentation
            .animated_windows()
            .contains(&LogicalWindowId(1)),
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
        !host
            .spaces
            .tiling_window_ids()
            .contains(&LogicalWindowId(1)),
        "a minimized window is no longer laid out"
    );
    assert!(
        !standins.presented_windows().contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let frames = seeded_flight_frames(&desktop);
    let mut targets = BTreeMap::new();
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, *from, *to);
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

    host.sync_windows(slat_platform_api::legacy::PassOrigin::DisplayReflow);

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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let frames = seeded_flight_frames(&desktop);
    for (index, (from, to)) in frames.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, *from, *to);
    }
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1), LogicalWindowId(2)]),
        "precondition: both seeded flights run"
    );
    let writes_before = writer.writes().borrow().len();

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        // The display now shows the same Space as a native fullscreen Space:
        // it is Visible, but Slat does not own it.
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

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
        BTreeSet::from([LogicalWindowId(1), LogicalWindowId(2)]),
        "a visible fullscreen Space keeps its transitions animating"
    );
}

/// Seed one park-path flight per managed window (windows 1..=2), with
/// covers, through the real decision body — the state a running animation
/// episode presents. Targets shift each slot origin left 60pt (the on-screen
/// gate requires full containment).
pub(crate) fn seed_two_flights(
    host: &mut EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    writer: &ScriptedWindowWriter,
    standins: &mut dyn StandInPresenter,
    desktop: &ScriptedDesktop,
) {
    for index in 0..2 {
        let window_id = WindowId(index + 1);
        let from = desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        let to = Rect::new(
            from.origin.x.max(60.0) - 60.0,
            from.origin.y,
            from.size.width,
            from.size.height,
        );
        seed_stand_in_flight(host, writer, standins, window_id, from, to);
    }
}

/// Ticket 06: when the interrupted transition's newest target cannot be
/// written (its window left every Known Space), the animation layer restores
/// the pre-animation frame instead and says which path it took. The cover
/// leaves after the restore, so nothing is left animating a window no
/// reconcile will lay out.
#[test]
fn an_unobtainable_target_restores_the_pre_animation_frame() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    seed_two_flights(&mut host, &writer, &mut standins, &desktop);
    // The pre-animation frame is the rect the cover first showed.
    let origin = standins
        .presentations
        .borrow()
        .iter()
        .find(|(window_id, _, _)| *window_id == LogicalWindowId(1))
        .map(|(_, rect, _)| *rect)
        .expect("the seeded cover shows the pre-flight frame");
    // The window leaves every Known Space without a per-window fact: the
    // landing has nowhere to go, so the pre-animation frame is restored.
    host.spaces
        .remove_windows_from_space(SpaceId(1), &[LogicalWindowId(1)]);
    let writes_before = writer.writes().borrow().len();

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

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
        !host
            .presentation
            .animated_windows()
            .contains(&LogicalWindowId(1)),
        "the restored window no longer animates"
    );
    assert!(
        !standins.presented_windows().contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    seed_two_flights(&mut host, &writer, &mut standins, &desktop);
    // Only the window whose landing is refused; the other still lands.
    writer.reject_window(WindowId(1));
    let writes_before = writer.writes().borrow().len();

    // The engine timeline reaches the end of its segments on the next ticks;
    // the loop boundary below emits the landings serially, one window per
    // call (ADR-0044 §3).
    settle_frame_animations(&mut host);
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
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        !host
            .presentation
            .animated_windows()
            .contains(&LogicalWindowId(1)),
        "the refused window's timeline is dropped, not left animating"
    );
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    seed_two_flights(&mut host, &writer, &mut standins, &desktop);
    // The window leaves every Known Space: there is no target to land on, so
    // only the pre-animation restore remains — and the writer refuses it.
    host.spaces
        .remove_windows_from_space(SpaceId(1), &[LogicalWindowId(1)]);
    writer.reject_window(WindowId(1));

    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        !host
            .presentation
            .animated_windows()
            .contains(&LogicalWindowId(1)),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The flights are seeded through the real presentation decision (the
    // amended predicate routes only limit-violating targets to the park
    // path), one per managed window; no drain runs before the external
    // fact, so both flights are still in flight when it arrives.
    seed_two_flights(&mut host, &writer, &mut standins, &desktop);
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

/// Item #167: a covered leg's cover flight and the real window's landing are
/// one timeline. The cover's last frame and the real window's placement write
/// happen in the same engine tick, at the spec's endpoint — never "the cover
/// finishes, then the real window appears a boundary later".
#[test]
fn a_covered_legs_cover_and_real_landing_end_on_the_same_tick() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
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
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    let id = WindowId(1);
    let from = desktop_state.borrow().windows[0]
        .frame
        .expect("the live frame");
    let to = current_layout_targets(&host)[&legacy_surface_to_logical(id)];
    seed_stand_in_flight(&mut host, &writer, &mut standins, id, from, to);

    let start = Instant::now();
    let mut cover_end_tick = None;
    let mut landing_tick = None;
    for step in 0..=170 {
        let now = start + Duration::from_millis(step * 10);
        // The production loop's order: frames first, then the acking
        // rebuilt. Keep it here so a lost boundary shows up as a false
        // assertion, not as a test-side ordering artifact.
        host.advance_frame_animations(now);
        if cover_end_tick.is_none()
            && host
                .stand_in_frame_animation(crate::test_support_ids::legacy_surface_to_logical(id))
                .is_none()
        {
            cover_end_tick = Some(step);
        }
        let places_before = writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == id && write.kind.is_place())
            .count();
        host.drain_transition_completions();
        let places_after = writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == id && write.kind.is_place())
            .count();
        if landing_tick.is_none() && places_after > places_before {
            landing_tick = Some(step);
        }
        if landing_tick.is_some() {
            break;
        }
    }

    let cover_end_tick = cover_end_tick.expect("the cover timeline ends");
    let landing_tick = landing_tick.expect("the cover's endpoint lands the real window");
    assert_eq!(
        cover_end_tick, landing_tick,
        "the cover's last frame and the real window's landing share one tick"
    );
    let live = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == id)
        .expect("window 1 exists")
        .frame
        .expect("the real frame is readable");
    assert_eq!(live, to, "the landing wrote the cover's endpoint");
    assert!(
        !standins
            .presented_windows()
            .contains(&crate::test_support_ids::legacy_surface_to_logical(id)),
        "the identity switch withdraws the cover at the same endpoint"
    );
}
