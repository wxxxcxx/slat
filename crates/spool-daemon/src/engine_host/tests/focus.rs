use super::*;

/// An unreadable focus fact during a membership change keeps the derived owner
/// and reuses the existing bounded retry and one-diagnostic contract.
#[test]
fn membership_change_with_unreadable_focus_keeps_the_owner_and_schedules_one_retry() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();
    let unreadable_reports = || {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count()
    };
    let reported_before = unreadable_reports();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().fail_focused_window = true;

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "an unreadable fact is not evidence that focus moved, so the owner is retained"
    );
    assert_eq!(
        unreadable_reports(),
        reported_before + 1,
        "one failure episode reports one diagnostic"
    );
    assert_eq!(
        host.focus_guard.focus_read_retries, 1,
        "the unreadable fact schedules exactly one bounded retry"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(1),
        "the retry is scheduled through the existing unreadable-focus reason"
    );
}

#[test]
fn focus_command_activates_the_winner_and_presents_the_same_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2)))
    );

    host.execute(EngineCommand::Toggle);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
}

#[test]
fn disabled_backdrop_config_presents_no_focus_surface() {
    let zero_padding = spool_domain::LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: zero_padding,
            backdrop: spool_domain::BackdropConfig {
                enabled: false,
                ..spool_domain::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "backdrop.enabled = false must stop presenting even a focused tiling window"
    );
}

#[test]
fn focus_command_presents_tree_geometry_before_known_full_screen_coverage() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .expect("winner is a live window")
        .is_full_screen = true;

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "focus adoption must publish the new Focus Owner's tree geometry before coverage is known"
    );
}

#[test]
fn focus_command_presents_tree_geometry_while_snapshot_is_pending_and_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an invalidated snapshot and refused live read must not block tree placement"
    );
}

#[test]
fn focus_command_keeps_tree_geometry_when_coverage_fact_is_unknown() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an unknown coverage fact must not hide the new Focus Owner's bubble"
    );
}

#[test]
fn focus_command_hides_for_a_known_full_screen_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: None,
            is_full_screen: true,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a known full-screen fact must keep the border from being drawn"
    );
}

#[test]
fn focus_command_hides_for_a_known_screen_covering_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: false,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a remembered frame that covers the visible frame must count as coverage"
    );
}

#[test]
fn focus_command_uses_the_latest_remembered_coverage_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(Rect::new(0.0, 25.0, 400.0, 300.0)),
            is_full_screen: false,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Left,
        floating_entry: None,
    });
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "a newer non-covering fact must replace the earlier full-screen fact"
    );
}

#[test]
fn system_activation_adopts_background_focus_while_snapshot_is_pending() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "background focus facts must be adopted without waiting for a full snapshot"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the adopted focus before the snapshot gate opens"
    );
}

/// The click that activates an application must move the Focus Owner and the
/// backdrop in the same event turn, not on the next reconcile after a full AX
/// inventory capture. The snapshot generation still names the previous owner
/// here; only the live read names the clicked window.
#[test]
fn application_activation_adopts_the_live_focus_without_waiting_for_a_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().backdrop.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the live focus fact must be adopted in the event handler itself"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the live fact before any reconcile runs"
    );
}

/// The engine loop keeps calling the pending-snapshot fast path for as long as
/// the next generation is being captured. That path must not re-adopt the
/// previous application's retained fact and undo the live answer.
#[test]
fn a_live_focus_adoption_is_not_undone_by_a_stale_background_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().latest_focused = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    for _ in 0..3 {
        host.on_tick();
        assert_eq!(
            host.focused_window_id(),
            Some(WindowId(2)),
            "the retained fact must follow the live read, not revert to the old owner"
        );
    }
}

/// An unreadable live read must not steal focus; the reconcile the event
/// schedules still adopts the fresh fact.
#[test]
fn an_unreadable_live_focus_read_keeps_the_previous_owner_until_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_now = true;
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable live read is not evidence that focus moved"
    );

    world.borrow_mut().fail_focused_now = false;
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the reconcile that follows adopts the readable fact"
    );
}

#[test]
fn system_activation_without_a_background_focus_fact_keeps_the_previous_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unknown focus fact must never guess a new Focus Owner"
    );
}
