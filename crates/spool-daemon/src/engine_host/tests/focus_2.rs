use super::*;

#[test]
fn system_activation_fast_path_still_requeues_the_full_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::ApplicationActivated)
            .copied(),
        Some(1),
        "the early focus adoption must not consume the dirty mark"
    );

    assert!(
        !host.scheduler.dirty_reason_counts().is_empty(),
        "the clock must retain the dirty mark while the snapshot is pending"
    );
    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert!(
        world.borrow_mut().snapshot_commits > 0,
        "the next snapshot must run the full reconcile and commit"
    );
}

#[test]
fn background_focus_adoption_follows_a_changed_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(2)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "the early path must adopt the latest background focused fact"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(1)))
    );
}

#[test]
fn background_focus_adoption_raises_the_floating_layer_like_the_slow_path() {
    let (mut host, world, _, floating) = host_with_dialog();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().raised.clear();
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(floating);

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(floating));
    assert!(
        world.borrow().raised.contains(&floating),
        "a floating focus adopted from background facts must still be raised"
    );
}

#[test]
fn background_focus_adoption_ignores_suppressed_system_focus_until_the_pointer_moves() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.focus_guard.suppressed_system_focus = Some((WindowId(2), world.borrow().pointer));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a refused activation must not reclaim focus before the pointer moves"
    );
}

#[test]
fn background_focus_adoption_clears_suppression_when_a_new_focus_wins() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.focus_guard.suppressed_system_focus = Some((WindowId(2), Point::new(50.0, 50.0)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.focus_guard.suppressed_system_focus, None,
        "adopting a new focus fact must release the stale suppression"
    );
}

/// An unreadable AX focus read must not freeze the Focus Owner silently.
///
/// The engine keeps the previous owner (an unreadable fact is not evidence
/// that focus moved), reports the failure once so it is diagnosable, and
/// schedules a bounded number of retries so a transient AX failure heals
/// without waiting for an unrelated system event.
#[test]
fn unreadable_focus_is_retried_a_bounded_number_of_times_and_reported_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    for _ in 0..12 {
        host.on_tick();
    }

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable focus read must never guess a new Focus Owner"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(u64::from(FOCUS_READ_RETRY_LIMIT)),
        "the engine retries an unreadable focus read a bounded number of times"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count(),
        1,
        "a persistent focus failure is reported once, not once per retry"
    );
}

#[test]
fn focus_command_in_the_visible_space_activates_without_switching() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "a window already in the Visible Space needs no switch"
    );
}

#[test]
fn focus_command_refuses_activation_when_the_live_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_spaces_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(result, EngineCommandResult::Focused { .. }));
    assert!(
        world.borrow().activated.is_empty(),
        "an unreadable live Space membership fails closed"
    );
    assert!(world.borrow().space_switch_requests.is_empty());
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the unreadable membership is diagnosed once"
    );
}

#[test]
fn ax_focus_in_an_invisible_space_keeps_the_visible_space_and_backdrop() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .expect("Space 8 is known")
            .all_window_ids(),
        vec![WindowId(2)]
    );
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();
    let focus_before = host.engine.focused_window_id();

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.focused_window_id(),
        focus_before,
        "focus ownership must not move to the invisible Space"
    );
    assert!(
        !world.borrow().backdrop_spaces.contains(&Some(SpaceId(8))),
        "the focus backdrop must never be presented on the invisible Space"
    );
}

#[test]
fn background_focus_in_an_invisible_space_cannot_move_the_current_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Window 2 tiles in Space 7, then moves to the known but hidden Space 8.
    host.engine.set_focused_window(Some(WindowId(2)));
    let moved =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);
    assert_eq!(moved, spool_domain::ContainerMoveOutcome::Moved);
    // Space 7 keeps a different Focus Owner, so only the background fact could
    // drag the current Space to 8.
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_focused = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "a background focus fact in a hidden Space must not move the current Space"
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus ownership must stay on the visible Space"
    );
    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "the background path must not present a hidden Space's backdrop: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn ax_focus_in_a_visible_space_still_updates_focus_and_its_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(host.engine.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.focus_guard.focus_display_id,
        Some(DisplayId("test".into())),
        "a visible-Space focus still records the display that shows it"
    );
}

#[test]
fn repeated_ax_focus_in_the_same_invisible_space_is_diagnosed_once() {
    let (mut host, _world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == INVISIBLE_AX_FOCUS_MESSAGE)
            .count()
    };

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(count(&diagnostics), 1, "the invisible focus is diagnosed");

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        count(&diagnostics),
        1,
        "the same (focused_space, current_space) pair is diagnosed only once"
    );
}
