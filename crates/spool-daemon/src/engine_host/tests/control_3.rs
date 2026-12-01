use super::*;

#[test]
fn an_own_process_window_that_is_not_a_stand_in_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a Spool drawing window without a presented stand-in cannot own the press"
    );
}

#[test]
fn an_unreadable_window_order_fails_open_and_is_diagnosed_once() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().fail_hit_test_order = true;
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "an unreadable order must not refuse a control the user pressed"
    );

    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in control z-order unreadable")
            .count()
    };
    assert_eq!(
        count(&diagnostics),
        1,
        "the fail-open decision is diagnosed"
    );

    // The grace period of the first action ends before the next press, and the
    // same window is not diagnosed a second time.
    host.expire_standin_control_actions();
    host.update_standin_control_hover(Point::new(10.0, 11.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 11.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 11.0)));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same window is diagnosed once, not on every press"
    );
}

/// The WindowServer on-screen list is not Space-scoped: it also contains
/// windows that belong to other Spaces at their own stacking positions. A
/// window that covers the pointer from another Space cannot own this press, so
/// it must never mask the stand-in.
#[test]
fn a_window_in_another_space_never_masks_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // In front of the stand-in and covering the pointer, but pinned to a
        // Space the user is not looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(8)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window on a different Space owns no part of this press"
    );
}

#[test]
fn a_disabled_or_missing_close_button_never_dispatches_close() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, _standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                close: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(Point::new(10.0, 10.0));

        let started = host.begin_standin_control_press(Point::new(10.0, 10.0));
        if availability.available {
            assert!(!started, "a disabled close button must not intercept");
        } else {
            // A hidden button leaves no gap: the now-leftmost minimize button
            // owns the first hit rect.
            assert!(
                started,
                "the missing close slot belongs to the next control"
            );
            assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
        }
        assert!(
            world.borrow().closed.is_empty(),
            "{availability:?}: the close action never dispatches"
        );
    }
}

#[test]
fn capability_probing_is_bounded_and_never_runs_on_the_pointer_path() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    for window in [WindowId(2), WindowId(3)] {
        standins.present(
            window,
            DomainRect::new(500.0, 0.0, 400.0, 300.0),
            StandInContent::Snapshot(None),
        );
        world
            .borrow_mut()
            .control_capabilities
            .insert(window, all_controls_enabled());
    }

    host.refresh_standin_control_capabilities();
    assert!(
        world.borrow().control_capability_reads <= 2,
        "at most two capabilities per reconcile, got {}",
        world.borrow().control_capability_reads
    );

    let reads_before = world.borrow().control_capability_reads;
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    let _ = host.begin_standin_control_press(Point::new(10.0, 10.0));
    let _ = host.update_standin_control_drag(Point::new(11.0, 10.0));
    let _ = host.finish_standin_control_press(Point::new(11.0, 10.0));
    assert_eq!(
        world.borrow().control_capability_reads,
        reads_before,
        "pointer paths must never read Accessibility"
    );
}

#[test]
fn clicking_the_minimize_control_minimizes_without_moving_the_real_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert_eq!(
        world.borrow().minimize_attempts,
        vec![WindowId(1)],
        "the minimize control asks the real window to minimize once"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "minimize needs no activation when the first write is accepted"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        0,
        "minimize never reveals or places the real window"
    );
    assert!(
        !world.borrow().frames.contains_key(&WindowId(1)),
        "no frame write may accompany the minimize"
    );
    assert!(
        standins.control_grace.borrow().contains(&WindowId(1)),
        "the action holds layout writes for its window"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn a_disabled_or_missing_minimize_button_never_dispatches() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                minimize: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(minimize_control_center());

        let presentation = standins
            .control_presentations
            .borrow()
            .last()
            .cloned()
            .expect("hover presents the controls");
        let shown = presentation
            .1
            .controls
            .iter()
            .any(|state| state.control == StandInControl::Minimize);
        assert_eq!(
            shown, availability.available,
            "{availability:?}: a missing minimize attribute hides the button"
        );
        // A disabled control still owns its slot but never intercepts; a
        // missing one leaves its slot to the next drawn control, so the old
        // coordinate may now belong to the green control. Either way the
        // minimize action never dispatches.
        let started = host.begin_standin_control_press(minimize_control_center());
        if started {
            assert!(host.finish_standin_control_press(minimize_control_center()));
        }
        assert!(
            world.borrow().minimize_attempts.is_empty(),
            "{availability:?}"
        );
    }
}

#[test]
fn a_minimize_write_returns_without_activating_or_pressing() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert_eq!(world.borrow().minimize_attempts, vec![WindowId(1)]);
    assert!(
        world.borrow().activated.is_empty(),
        "minimize never activates the window; a raise on a minimized window is what restores it"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "the pointer path must not press the title-bar button"
    );
    assert!(host.controls_are_pending_for(WindowId(1)));
}

#[test]
fn a_refused_minimize_write_presses_the_button_from_the_engine_loop() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "stand-in control write failed"
                && event.fields.get("action").map(String::as_str) == Some("write")
        }),
        "the refused write is its own diagnostic, not an activation retry"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "a refused write never activates the window"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "the press belongs to the engine loop, never the pointer path"
    );

    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();
    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "the button fallback runs exactly once"
    );
}

#[test]
fn a_late_minimize_fact_confirms_without_pressing() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    // The end state is already there even though its event never reached the
    // engine before the fallback deadline.
    world.borrow_mut().windows[0].is_minimized = true;
    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the direct state read confirms the action"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "a confirmed write never presses"
    );
}

#[test]
fn an_absent_minimize_fact_presses_once_and_is_diagnosed() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "the button fallback runs at most once"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("minimize")
                && event.fields.get("action").map(String::as_str) == Some("write")
                && event.fields.get("outcome").map(String::as_str) == Some("unconfirmed")
        }),
        "a write accepted but never reflected is its own diagnostic"
    );
    assert_eq!(
        world.borrow().minimize_attempts,
        vec![WindowId(1)],
        "the fallback presses the button instead of rewriting the attribute"
    );
}

#[test]
fn a_timed_out_button_is_diagnosed_once_and_does_not_block() {
    let (mut host, world, _standins, diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(1)));
        world.reject_presses_for = Some(WindowId(1));
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "stand-in control write failed"
                && event.fields.get("action").map(String::as_str) == Some("press")
                && event
                    .fields
                    .get("reason")
                    .is_some_and(|reason| reason.contains("timed out"))
        }),
        "the bounded button timeout is reported as a failure, not hidden"
    );
    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "a timed-out press is never retried"
    );
}
