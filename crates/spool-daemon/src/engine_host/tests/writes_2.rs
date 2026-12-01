use super::*;

#[test]
fn floating_move_echo_suppression_stays_window_scoped_typed_and_time_bounded() {
    let (mut host, _, _, id) = host_with_dialog();
    let _ = host.scheduler.take_for_tick();
    assert_eq!(
        host.move_floating_by(-10.0, 0.0),
        FloatingMoveOutcome::Applied
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an unrelated window's real move must remain dirty"
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(998)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowResized)),
        "an unrelated window's real resize must remain dirty"
    );
    host.on_window_fact(WindowFactChange::Minimized(id));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMinimized)),
        "a different fact type must not be absorbed"
    );

    std::thread::sleep(LAYOUT_GEOMETRY_ECHO_BURST + Duration::from_millis(1));
    host.on_window_fact(WindowFactChange::Moved(id));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an echo outside the suppression window must remain dirty"
    );
}

#[test]
fn settled_layout_writes_suppress_their_own_geometry_echo() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(2), Rect::new(30.0, 50.0, 320.0, 240.0));
    host.apply_current_layout();

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "settled layout writes must absorb their own geometry echoes"
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

#[test]
fn a_geometry_echo_expectation_expires_with_the_burst_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let to = Rect::new(20.0, 0.0, 100.0, 100.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), to);
    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            std::time::Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(host.scheduler.take_for_tick().is_none());
    std::thread::sleep(std::time::Duration::from_millis(120));
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved))
    );
}

pub(crate) fn absorbed_echo_diagnostics(
    diagnostics: &TestDiagnostics,
    skip: usize,
) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .skip(skip)
        .filter(|event| event.message == "layout geometry echo absorbed")
        .cloned()
        .collect()
}

pub(crate) fn move_and_resize_echo() -> LayoutGeometryEcho {
    LayoutGeometryEcho::for_transition(
        Instant::now(),
        WindowId(1),
        1,
        spool_domain::FrameTransition {
            from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            to: Rect::new(20.0, 0.0, 140.0, 100.0),
            kind: spool_domain::TransitionKind::Instant,
        },
    )
    .expect("a move and a resize arm both echo kinds")
}

#[test]
fn a_settled_tiled_write_stays_instant_and_a_park_keeps_the_instant_port() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().events.borrow_mut().clear();
    // Both windows start on-screen inside the display. Ticket 08 retired the
    // application's own animation for the tiled path, so even with
    // `windowFrameAnimation` on (the host default) the settled write is instant.
    assert!(host.window_frame_animation);
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            id,
            Rect::new(screen.origin.x, screen.origin.y, 200.0, 150.0),
        );
    }

    let report = run_settled_pass_on_engine(&mut host, None, screen);
    assert!(!report.window_results.is_empty());
    assert!(
        report
            .window_results
            .iter()
            .all(|result| result.transition.kind == spool_domain::TransitionKind::Instant),
        "every tiled settled write is instant"
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event.starts_with("write:")),
        "the tiled write uses the instant port"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no tiled write asks the application to animate"
    );

    // A window with a known off-screen frame is parked through the ordinary
    // instant port as well.
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(screen.origin.x - 500.0, screen.origin.y, 200.0, 150.0),
    );
    let report = run_settled_pass_on_engine(&mut host, None, screen);
    assert!(
        report
            .window_results
            .iter()
            .all(|result| result.transition.kind == spool_domain::TransitionKind::Instant),
        "a park stays instant"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("animated-write:"))
    );
}

/// Ticket 08: every tiled command entry (swap, insert, ratio, Slot Profile)
/// shares the one tiled policy, so none of them asks the application to
/// animate. The host's `windowFrameAnimation` is on; the writes still use the
/// instant port.
#[test]
fn every_tiled_entry_writes_through_the_instant_port() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    assert!(host.window_frame_animation);
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            id,
            Rect::new(screen.origin.x, screen.origin.y, 200.0, 150.0),
        );
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    );
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    );
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    );

    // The Insert entry is its own command: move the last window to the front
    // and prove it still writes through the instant port.
    host.engine.set_focused_window(Some(WindowId(2)));
    assert!(matches!(
        host.execute(EngineCommand::InsertFocused(spool_domain::ChainEdge::First)),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));

    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event.starts_with("write:")),
        "the entries actually wrote: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no tiled entry may use the app animation port: {events:?}"
    );
}

/// Ticket 08 successor to the retired animated-echo test: the tiled path has
/// no application animation to echo, so every tiled write arms only the strict
/// 100ms `LAYOUT_GEOMETRY_ECHO_BURST` even with `windowFrameAnimation` on. A
/// frame the application's own animation would have shown mid-flight
/// contradicts the requested target, so it is a real change, not an absorbed
/// echo.
#[test]
fn a_tiled_write_arms_only_the_instant_echo_burst() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert!(host.window_frame_animation);
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            id,
            Rect::new(screen.origin.x, screen.origin.y, 200.0, 150.0),
        );
    }
    host.engine.set_focused_window(Some(WindowId(1)));

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    let echo = host
        .layout_geometry_echoes
        .get(&WindowId(1))
        .copied()
        .expect("a tiled write arms an echo round");
    assert!(
        echo.suppress_until <= Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
        "the tiled echo is the strict instant burst, never the retired 400ms animated window"
    );
    // An application animation's intermediate frame contradicts the frame the
    // write asked for, so it is a mismatch rather than an absorbed echo.
    assert!(matches!(
        echo.decide(
            WindowFactChange::Moved(WindowId(1)),
            Some(Rect::new(-500.0, -500.0, 10.0, 10.0)),
        ),
        EchoDecision::Mismatched { .. }
    ));
}

#[test]
fn an_absorbed_layout_geometry_echo_leaves_one_info_diagnostic_per_round() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();
    // The round's expected frame, reported by the WindowServer, so the frame
    // comparison absorbs instead of rejecting the echo as a real change.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.0, 0.0, 140.0, 100.0));

    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));

    let first_round = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(
        first_round.len(),
        1,
        "one line per window per suppression round folds the round's other echoes into the first"
    );
    assert_eq!(first_round[0].level, spool_domain::DiagnosticLevel::Info);
    assert_eq!(
        first_round[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        first_round[0].fields.get("fact").map(String::as_str),
        Some("moved")
    );
    let remaining: u64 = first_round[0]
        .fields
        .get("suppression_remaining_ms")
        .expect("the line names the round's remaining budget")
        .parse()
        .expect("the remaining budget is whole milliseconds");
    assert!(
        remaining <= LAYOUT_GEOMETRY_ECHO_BURST.as_millis() as u64,
        "the remaining budget is bounded by the burst window"
    );

    // A later layout write re-arms the same window with a new round, which
    // gets its own line instead of staying silent for the rest of the epoch.
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    let both_rounds = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(both_rounds.len(), 2);
    assert_eq!(
        both_rounds[1].fields.get("fact").map(String::as_str),
        Some("resized")
    );
}

#[test]
fn facts_that_are_not_absorbed_leave_no_echo_diagnostic() {
    let (mut host, _world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: Rect::new(20.0, 0.0, 100.0, 100.0),
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );

    // A different fact kind is never absorbed.
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    // A fact kind this round does not expect is a genuine change and clears
    // the echo instead of being absorbed.
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    // Another window's move belongs to no echo round.
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "unabsorbed facts must not leave an absorption line"
    );

    // An expired round absorbs nothing, so it leaves no line either.
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    std::thread::sleep(LAYOUT_GEOMETRY_ECHO_BURST + Duration::from_millis(1));
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "an expired echo is not absorbed and is not diagnosed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "the expired echo's move stays a genuine Dirty Mark"
    );
}
