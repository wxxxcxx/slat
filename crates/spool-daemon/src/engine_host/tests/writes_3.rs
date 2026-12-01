use super::*;

/// Owner decision (`.scratch/wm-research/window-management-comparison.md`
/// §3.2): inside the suppression window the fact's frame decides. A frame the
/// write asked for, up to the layout tolerances, is the echo and is absorbed.
#[test]
fn an_echo_whose_window_server_frame_matches_the_write_is_absorbed() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    let expected = Rect::new(20.0, 0.0, 140.0, 100.0);
    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            7,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: expected,
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );
    // Within `rectangles_within_tolerance`: 1pt per origin coordinate and 2pt
    // per size dimension.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.5, 0.0, 141.0, 100.0));

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a frame the write asked for is an echo, not a Dirty Mark"
    );

    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("matched")
    );
    assert_eq!(
        absorbed[0]
            .fields
            .get("write_generation")
            .map(String::as_str),
        Some("7")
    );
}

/// A frame the write did not ask for is not an echo: the entry is dropped, the
/// fact marks dirty, and the mismatch is diagnosed apart from the `Info`
/// absorption line.
#[test]
fn an_echo_whose_window_server_frame_contradicts_the_write_is_a_real_change() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            9,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: Rect::new(20.0, 0.0, 140.0, 100.0),
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(90.0, 0.0, 140.0, 100.0));

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a frame the write did not ask for stays a genuine Dirty Mark"
    );

    let all: Vec<_> = diagnostics.0.borrow()[before..].to_vec();
    assert!(
        absorbed_echo_diagnostics(&diagnostics, before).is_empty(),
        "a contradicted echo must not leave the absorption line"
    );
    let mismatch = all
        .iter()
        .find(|event| event.message == "layout geometry echo did not match the write")
        .expect("the mismatch is diagnosed");
    assert_eq!(mismatch.level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        mismatch.fields.get("write_generation").map(String::as_str),
        Some("9")
    );
    assert_eq!(
        mismatch.fields.get("expected_frame").map(String::as_str),
        Some("20.0,0.0 140.0x100.0")
    );
    assert_eq!(
        mismatch.fields.get("observed_frame").map(String::as_str),
        Some("90.0,0.0 140.0x100.0")
    );
    assert!(
        !host.layout_geometry_echoes.contains_key(&WindowId(1)),
        "the contradicted round is done; later facts need a new write"
    );
}

/// A geometry fact for a window with no round of its own is untouched: it
/// marks dirty and leaves another window's round armed, exactly as before the
/// frame comparison.
#[test]
fn a_geometry_fact_outside_the_echo_round_is_untouched() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.0, 0.0, 140.0, 100.0));
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());

    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a window with no round is a genuine Dirty Mark"
    );
    assert!(
        absorbed_echo_diagnostics(&diagnostics, before).is_empty(),
        "the outside fact leaves no absorption line"
    );
    assert!(
        host.layout_geometry_echoes.contains_key(&WindowId(1)),
        "another window's fact must not disarm this round"
    );
}

/// With no recorded write target there is no evidence either way. Absorbing is
/// the conservative side, but the line says the check had no expectation.
#[test]
fn an_echo_without_a_recorded_expectation_is_absorbed_with_a_diagnostic() {
    let (mut host, _world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho {
            suppress_until: Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
            window: WindowId(1),
            generation: 3,
            expects_moved: true,
            expects_resized: true,
            expected_frame: None,
            diagnosed: false,
            exempt_tween: false,
        },
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "missing expectation is not evidence of a user move"
    );
    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("expectation-missing")
    );
}

/// An adapter that cannot report the WindowServer frame leaves the comparison
/// without evidence; that is absorbed too, and the line says so.
#[test]
fn an_echo_with_an_unreadable_window_server_frame_is_absorbed_with_a_diagnostic() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    // The fixture answers `window_server_frame` from its injected map first and
    // from the written frames after; removing both leaves no observed frame.
    world.borrow_mut().window_server_frames.remove(&WindowId(1));
    world.borrow_mut().frames.remove(&WindowId(1));

    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unreadable frame is not evidence of a user move"
    );
    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("unreadable")
    );
}

#[test]
fn a_rejected_layout_write_does_not_seed_geometry_echo() {
    let (mut host, world, _) = host_with_state();
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().reject_writes_for = Some(WindowId(1));

    host.apply_current_layout();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a refused write must not suppress the next genuine move")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}
