/// Ticket 02 (ADR-0044 §1/§4): the WindowGone survivor refill direct-writes
/// once with animation intent, and the write arms the bounded tween
/// exemption — the echo absorbs mid-tween frames without judging them, the
/// compositor cross-check waits until the window expires, and at expiry the
/// existing bounded retry judges the settled frame.
pub(crate) mod window_gone_direct_write {
    use super::super::*;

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
    fn a_window_gone_pass_direct_writes_the_survivors_and_arms_the_tween_exemption() {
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

        let mut geometry_writes = writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| {
                matches!(
                    write.kind,
                    spool_testkit::ScriptedWriteKind::Place
                        | spool_testkit::ScriptedWriteKind::Park
                )
            })
            .map(|write| write.window_id)
            .collect::<Vec<_>>();
        geometry_writes.sort();
        assert_eq!(
            geometry_writes,
            vec![WindowId(3)],
            "the surviving tail window refills through one ordinary write"
        );
        assert!(
            writer
                .writes()
                .borrow()
                .iter()
                .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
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
    fn the_instant_configuration_arms_the_burst_not_the_tween_exemption() {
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
            .filter(|write| {
                matches!(
                    write.kind,
                    spool_testkit::ScriptedWriteKind::Place
                        | spool_testkit::ScriptedWriteKind::Park
                )
            })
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
            .filter(|write| {
                matches!(
                    write.kind,
                    spool_testkit::ScriptedWriteKind::Place
                        | spool_testkit::ScriptedWriteKind::Park
                )
            })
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
}
