//! Write paths: instant writes, WindowGone refills and the tween exemption.

use super::super::*;
use super::echo_suppression::absorbed_echo_diagnostics;
use crate::identity_bridge::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

/// Item #131's event-storm defense stays intact: a WindowMoved/WindowResized
/// reconcile keeps its instant semantics — a drifted window covered by a
/// move- or resize-fact reconcile writes at once with no cover, park or
/// timeline, even under the default animation configuration.
#[test]
fn move_and_resize_facts_still_reconcile_instantly() {
    for fact in [
        WindowFactChange::Moved(WindowId(2)),
        WindowFactChange::Resized(WindowId(2)),
    ] {
        let scenario = scripted_scenario(&[1, 2]);
        let writer = scenario.writer.clone();
        let desktop_state = scenario.desktop.state();
        let standins = RecordingEngineStandIns::default();
        let mut host = host_with_scripted_config(
            scenario,
            pinned_transition_mechanism_config(),
            Box::new(standins.clone()),
        );
        host.start();
        drift_scripted_window(&desktop_state, WindowId(2), 60.0);
        writer.writes().borrow_mut().clear();
        standins.presentations.borrow_mut().clear();

        host.on_window_fact(fact);
        host.on_tick();

        let writes = writer.writes().borrow().clone();
        assert!(
            writes.iter().all(|write| !write.kind.is_park()),
            "{fact:?}: no park legs on the instant path: {writes:?}"
        );
        assert!(
            writes
                .iter()
                .any(|write| write.kind.is_place() && write.window_id == WindowId(2)),
            "{fact:?}: the drifted window is placed at once: {writes:?}"
        );
        assert!(
            standins.presentations.borrow().is_empty(),
            "{fact:?}: a move-fact reconcile starts no cover: {:?}",
            standins.presentations.borrow()
        );
        assert!(
            standins
                .transition_resize_parking_suppressed
                .borrow()
                .iter()
                .all(BTreeSet::is_empty),
            "{fact:?}: no window ever entered the animating set"
        );
    }
}

/// Item #131 Fix C: an AX enumeration lag can postpone a closed window's
/// removal past the real WindowVanished pass, so the pass that actually
/// removes it runs on an unrelated reason (ApplicationActivated in the
/// diag-131b timeline) with origin `Background`. Without the fix that pass
/// writes the survivors' fill instantly — the WindowGone origin was already
/// consumed by the empty earlier pass and the removal's reflow never
/// animates. The membership reconcile now defers the fill: it marks
/// `WindowVanished` and skips its own layout step, so the next tick re-runs
/// the layout with the `WindowGone` origin and the survivor begins a
/// timeline like any other removal.
#[test]
fn a_lagged_removal_in_a_background_pass_defers_the_fill_to_a_window_gone_pass() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    // The snapshot lag: window 1 disappears from the AX enumeration without
    // its fact arriving, so no dirty mark carries the removal. The engine
    // tree still holds it (the enumeration is the membership truth, not the
    // fact stream).
    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    // An unrelated reason drives the pass that catches up with the lag.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(999)));
    host.on_tick();

    // The deferred fill: no write, no cover this pass.
    assert!(
        writer.writes().borrow().is_empty(),
        "the lagged pass must not write the fill instantly: {:?}",
        writer.writes().borrow()
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "the lagged pass starts no cover: {:?}",
        standins.presentations.borrow()
    );
    // The mark it leaves: the next tick runs with the WindowGone origin.
    // Peek and requeue: taking alone would consume the mark the next tick
    // needs (the scheduler has no read-only peek).
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the lagged removal leaves a dirty mark");
    assert_eq!(
        mark.pass_origin(),
        spool_domain::PassOrigin::WindowGone,
        "the deferred fill rides the WindowGone origin: {:?}",
        mark.reasons().collect::<Vec<_>>()
    );
    host.scheduler.requeue_for_tick(mark);

    // The next tick: the survivor animates into the freed space.
    host.on_tick();
    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows().len(),
        1,
        "the deferred WindowGone pass starts one timeline: {writes:?}"
    );
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(2)]),
        "the survivor is the one window in flight"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no stand-in covers the survivor"
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(2))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
}

/// Item #131 Fix C's dedup: a tiling member removed inside a pass whose
/// origin already animates must not defer again. The pass ran with the
/// WindowGone origin (the real Vanished fact's own tick), its layout step
/// animates the survivors, and no extra mark is left behind — a second mark
/// would re-run the layout and double-animate the same reflow.
#[test]
fn a_removal_in_a_window_gone_pass_does_not_defer_the_fill_again() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    // The removal rides its own fact: the enumeration and the fact arrive
    // together, so the WindowVanished pass itself does the removal.
    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    // The pass animated: the survivor refilled through the direct-write
    // path — one animation-intent write, no stand-in, nothing parks.
    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows().len(),
        1,
        "the WindowGone pass starts the survivor's timeline: {writes:?}"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no stand-in covers the survivor"
    );

    // No second mark: the reflow ran once, the next tick re-runs no layout
    // and issues no second write.
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an animatable pass leaves no deferred mark behind"
    );
    let writes_before = writer.writes().borrow().len();
    host.on_tick();
    let writes = writer.writes().borrow().clone();
    // The tick advances the in-flight timeline (its frames land with animation
    // intent); it must not issue a second *layout pass* write.
    let instant_writes = writes[writes_before..]
        .iter()
        .filter(|write| {
            matches!(
                &write.kind,
                spool_testkit::ScriptedWriteKind::Layout(intent)
                    if matches!(
                        intent.kind,
                        spool_domain::WriteKind::Place {
                            transition: spool_domain::TransitionKind::Instant,
                            ..
                        }
                    )
            )
        })
        .count();
    assert_eq!(
        instant_writes,
        0,
        "the next tick issues no second layout write: {:?}",
        &writes[writes_before..]
    );
}

#[test]
fn scripted_reconcile_writes_only_an_externally_displaced_window_and_absorbs_the_echo() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    let tree = current_view(&host.spaces).spine_tree();
    let layouts = tree.compute_layout(host.target_display().unwrap().visible_frame);
    let target = layouts[&tree.find_leaf(LogicalWindowId(2)).unwrap().0];
    let displaced = Rect::new(17.0, 31.0, target.size.width, target.size.height);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .frame = Some(displaced);

    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(writer.writes().borrow().is_empty(), "facts only mark dirty");
    host.on_tick();

    let geometry_writes = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| write.kind.is_layout_write())
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    assert_eq!(geometry_writes, vec![WindowId(2)]);
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    let dirty = host.scheduler.take_for_tick();
    assert!(
        dirty.is_none(),
        "Spool's own move echoes must not enqueue another reconcile: {:?}",
        dirty.map(|mark| mark.reasons().collect::<Vec<_>>())
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowResized)),
        "a move-only write must not swallow a later real resize"
    );
}

#[test]
fn scripted_resize_echo_does_not_swallow_a_later_real_move() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    {
        let state = desktop.state();
        let mut state = state.borrow_mut();
        let window = state
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        let frame = window.frame.unwrap();
        window.frame = Some(Rect::new(
            frame.origin.x,
            frame.origin.y,
            frame.size.width - 40.0,
            frame.size.height,
        ));
    }

    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    host.on_tick();

    assert_eq!(
        writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.kind.is_layout_write())
            .map(|write| write.window_id)
            .collect::<Vec<_>>(),
        vec![WindowId(2)]
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(host.scheduler.take_for_tick().is_none());
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a resize-only write must not swallow a later real move"
    );
}

#[test]
fn directional_hotkey_floating_move_absorbs_its_echo_but_an_unrelated_move_stays_dirty() {
    let (mut host, world, _, id) = host_with_dialog();
    host.poll_session_window_set();
    let truth = layout_truth_snapshot(&host);
    let reconciles_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(layout_truth_snapshot(&host), truth);

    host.on_window_fact(WindowFactChange::Moved(id));
    host.on_window_fact(WindowFactChange::Resized(id));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the hotkey Floating Move's matching geometry echoes must be absorbed"
    );
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(world.borrow().writes, 1);

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an unrelated window's real move must still mark layout dirty"
    );
}

#[test]
fn scripted_floating_move_preserves_layout_truth_and_absorbs_its_geometry_echo() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.execute(EngineCommand::SetSlotProfileRatio {
        slot: 0,
        ratio: 0.37,
    });
    host.spaces.add_floating_window(LogicalWindowId(3));
    host.spaces.focus_floating_window(LogicalWindowId(3));
    scripted_focus(&desktop, Some(WindowId(3)));
    host.note_focus_event(Some(WindowId(3)));
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let before_frame = desktop.state().borrow().windows[2].frame.unwrap();
    let before_view = current_view(&host.spaces);
    let before_chain = before_view.window_chain().window_ids();
    let before_profile = before_view.slot_profile().clone();
    let before_order = before_view.floating_layer().order().to_vec();
    let before_recency = before_view.floating_layer().recency().to_vec();
    let before_focus = before_view.focus_owner(host.focus_event().map(legacy_surface_to_logical));
    let reconciles_before = host.completed_reconciles;
    writer.writes().borrow_mut().clear();

    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Applied
    );

    let writes = writer.writes().borrow().clone();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].window_id, WindowId(3));
    assert!(writes[0].kind.is_place());
    assert_eq!(
        writes[0].frame,
        Some(Rect::new(
            before_frame.origin.x - 24.0,
            before_frame.origin.y - 13.0,
            before_frame.size.width,
            before_frame.size.height,
        ))
    );

    let after_view = current_view(&host.spaces);
    assert_eq!(after_view.window_chain().window_ids(), before_chain);
    assert_eq!(after_view.slot_profile(), &before_profile);
    assert_eq!(
        after_view.focus_owner(host.focus_event().map(legacy_surface_to_logical)),
        before_focus
    );
    assert_eq!(after_view.floating_layer().order(), before_order);
    assert_eq!(after_view.floating_layer().recency(), before_recency);

    host.on_window_fact(WindowFactChange::Moved(WindowId(3)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(3)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the move's geometry echoes must not leave a Dirty Mark"
    );
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(writer.writes().borrow().len(), 1);
}

/// The tween echo absorbs a mid-flight WindowServer frame — neither the
/// origin nor the target — without a Dirty Mark, and says so
/// ("tween-in-flight"). The exemption window covers the tween's measured
/// upper bound (0.27s) plus margin, far past the landing burst; at
/// expiry the same fact is judged again.
#[test]
fn a_tween_echo_absorbs_a_mid_flight_frame_and_expires_into_a_real_change() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let to = Rect::new(20.0, 0.0, 100.0, 100.0);
    // The tween is mid-flight: the compositor's frame is neither the
    // origin nor the target — exactly what the exemption must not judge.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(12.0, 0.0, 100.0, 100.0));
    assert!(
        host.echo_ledger.arm_round(
            Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: spool_domain::TransitionKind::Animated,
            },
        ),
        "a move arms a tween echo"
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a mid-tween frame is the expectation, not a user move"
    );
    let absorbed = absorbed_echo_diagnostics(&diagnostics, 0);
    assert_eq!(absorbed.len(), 1, "the absorb is visible, not silent");
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("tween-in-flight"),
        "the diagnostic says the tween is in flight, not that frames matched"
    );
    let echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .copied()
        .expect("the absorbed round stays armed");
    let remaining = echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the 270ms tween bound + margin, not the landing burst: {remaining:?}"
    );
    assert!(
        echo.exempt_tween,
        "the tween echo absorbs without frame judgment"
    );

    std::thread::sleep(Duration::from_millis(420));
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "at expiry the fact is judged again: the tween's settle, or a real move"
    );
}

/// A WindowGone pass refills the survivors through the direct-write path:
/// one ordinary write per survivor, zero park, and the tween exemption
/// armed for every written survivor. A mid-flight compositor frame is
/// absorbed; at expiry the fact is judged again.
#[test]
fn a_window_gone_pass_starts_survivor_animations_and_arms_the_guard() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(TestStandIns::default()),
    );
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    host.echo_ledger.clear();

    // The removal: window 2 vanishes; the survivors refill the freed
    // space. With equal slots both remaining windows re-slot, and both
    // targets are disjoint from every still-present frame.
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(3)]),
        "the surviving tail window animates into the freed space"
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| !write.kind.is_park()),
        "zero park: the refill is the direct-write path (ADR-0044 §1)"
    );
    let echo = host
        .echo_ledger
        .round_state(WindowId(3))
        .expect("the write armed an echo round");
    assert!(
        echo.exempt_tween,
        "the animation-intent write arms the tween exemption, not the burst"
    );
    let remaining = echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the tween's measured bound: {remaining:?}"
    );
    assert!(
        host.echo_ledger.round_state(WindowId(1)).is_none(),
        "an untouched survivor arms no echo"
    );

    // Mid-flight: window 3's compositor frame is between origin and
    // target. The exemption absorbs the echo without judging it.
    desktop
        .state()
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(3), Rect::new(0.0, 0.0, 10.0, 10.0));
    host.on_window_fact(WindowFactChange::Moved(WindowId(3)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a mid-tween frame is not a user move"
    );

    // Expiry: the same fact is judged again and marks the reconcile —
    // the bounded retry path converges from here.
    std::thread::sleep(Duration::from_millis(420));
    host.on_window_fact(WindowFactChange::Moved(WindowId(3)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "at expiry the fact is judged again"
    );
}

/// With `layoutTransitionAnimation = false` the pass stays instant
/// (ADR-0042's strategy selection): the writes arm the landing burst, not
/// the tween exemption.
#[test]
fn the_instant_configuration_arms_the_burst_not_the_animation_guard() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            layout_transition_animation: false,
            ..pinned_transition_mechanism_config()
        },
        Box::new(TestStandIns::default()),
    );
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    host.echo_ledger.clear();

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let mut geometry_writes = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| write.kind.is_layout_write())
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    geometry_writes.sort();
    assert_eq!(
        geometry_writes,
        vec![WindowId(3)],
        "the instant strategy writes the survivor once, with no tween"
    );
    let echo = host
        .echo_ledger
        .round_state(WindowId(3))
        .expect("the write armed an echo round");
    assert!(
        !echo.exempt_tween,
        "an instant write arms the landing burst, not the tween exemption"
    );
    let remaining = echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining <= Duration::from_millis(150),
        "the burst stays the 100ms landing window: {remaining:?}"
    );
}

/// `windowFrameAnimation = false` is the direct-write switch, not just
/// Floating Move's (ticket 04, ADR-0044 §5): the refill writes instant
/// even though the transition switch is on, and arms the burst, not the
/// tween exemption.
#[test]
fn the_direct_write_switch_off_writes_instant_too() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            window_frame_animation: false,
            ..pinned_transition_mechanism_config()
        },
        Box::new(TestStandIns::default()),
    );
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    host.echo_ledger.clear();

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let mut geometry_writes = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| write.kind.is_layout_write())
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    geometry_writes.sort();
    assert_eq!(
        geometry_writes,
        vec![WindowId(3)],
        "the switch off makes the refill an instant write"
    );
    let echo = host
        .echo_ledger
        .round_state(WindowId(3))
        .expect("the write armed an echo round");
    assert!(
        !echo.exempt_tween,
        "an instant write arms the landing burst, not the tween exemption"
    );
}
