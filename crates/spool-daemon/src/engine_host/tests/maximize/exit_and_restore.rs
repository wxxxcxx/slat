//! Leaving Maximize: restoring parked neighbours under readback pressure.

use super::super::*;

/// Maximize's own writes invalidate the AX snapshot. The exit cannot wait for
/// the next generation (a full capture outlasts the command), so it resolves
/// every frame from the Window Chain and the constraints Layout Memory already
/// knows, writes them, and proves the visible ones with WindowServer bounds.
/// The parked neighbour must come back inside the same command.
#[test]
fn maximize_exit_restores_parked_neighbours_in_the_same_command_after_snapshot_invalidation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.spaces.parks_real_window(WindowId(2)),
        "the neighbour is parked"
    );

    let visible_frame = host.target_display().unwrap().visible_frame;
    let (expected_one, expected_two) = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        (
            layouts[&tree.find_leaf(WindowId(1)).unwrap().0],
            layouts[&tree.find_leaf(WindowId(2)).unwrap().0],
        )
    };

    // The Maximize writes invalidated the snapshot the exit used to wait for.
    let ensures_before = world.borrow().snapshot_ensures;
    let bounds_before = world.borrow().bounds_reads;
    let activated_before = world.borrow().activated.len();
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    world.borrow().events.borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        Some(&expected_two),
        "the parked neighbour comes back inside the exit command"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&expected_one),
        "the target returns to its slot"
    );
    assert!(
        !host.spaces.parks_real_window(WindowId(2)),
        "no neighbour is left parked"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the exit must not wait for a new AX generation"
    );
    assert!(
        world.borrow().bounds_reads > bounds_before,
        "the exit proves its writes with WindowServer bounds instead of AX"
    );
    assert!(
        !host.layout_deferred(),
        "a WindowServer-verified exit is not a deferred layout"
    );
    assert_eq!(
        world.borrow().activated.last().copied(),
        Some(WindowId(1)),
        "exit hands focus back to the window that was maximized"
    );
    assert!(
        world.borrow().activated.len() > activated_before,
        "the exit activates the restored target explicitly"
    );
}

/// The exit plan must not place a window it already knows cannot fit its slot.
/// A known minimum larger than the container resolves straight to the parked
/// proxy presentation: one offscreen write behind a cover, never a visible
/// write to the slot followed by a second move.
#[test]
fn maximize_exit_parks_a_constrained_target_without_writing_the_slot_first() {
    let stand_ins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(stand_ins.clone()), Box::new(TestInteraction));
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.spaces).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(WindowId(1)).unwrap().0]
    };
    let writes_before = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count();
    stand_ins.presentations.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    let parked = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the constrained target is parked offscreen: {parked:?}"
    );
    assert!(
        !spool_domain::rectangles_within_tolerance(slot, parked),
        "the target never lands in the slot it cannot fit"
    );
    let writes = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count()
        - writes_before;
    assert_eq!(
        writes, 1,
        "the exit parks the target once instead of placing it and moving it again"
    );
    let presented = stand_ins.presentations.borrow();
    assert!(
        presented
            .iter()
            .any(|(window_id, rect, _)| *window_id == WindowId(1)
                && spool_domain::rectangles_within_tolerance(slot, *rect)),
        "the cover takes the slot the real window cannot occupy"
    );
    assert!(
        host.spaces.parks_real_window(WindowId(1)),
        "the parked presentation is recorded in Layout Memory"
    );
}

/// When the WindowServer readback cannot confirm a visible placement, the exit
/// keeps the honest fallback: mark the scheduler dirty and report the deferral
/// so the next reconcile retries. It is not the normal path.
#[test]
fn maximize_exit_marks_the_layout_deferred_when_windowserver_bounds_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_windows = true;
    world.borrow_mut().fail_windows_until_snapshot_ensured = true;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        host.layout_deferred(),
        "an unverified exit must report the deferral instead of claiming it landed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the unverified write"
    );
}

/// A WindowServer frame that does not match yet is not a failed exit: the
/// write was accepted and the application applies geometry asynchronously. The
/// exit schedules a retry but must not report a deferred layout.
#[test]
fn maximize_exit_retries_a_mismatched_windowserver_frame_without_reporting_deferred() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // The application ignores the requested geometry and reports a different
    // frame to the window server.
    world.borrow_mut().clamp_frames_to = Some(Rect::new(0.0, 25.0, 200.0, 200.0));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        !host.layout_deferred(),
        "an accepted write whose frame trails must not be reported as deferred"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the frame that did not land"
    );
}

/// A Maximize press right after an exit must not depend on a fresh AX focus
/// snapshot: the exit's own writes invalidate it. The engine's Focus Owner
/// still names a managed window, so the chord is consumed and the press enters.
#[test]
fn maximize_press_after_exit_uses_the_engine_focus_when_ax_focus_is_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    // The exit invalidated the AX snapshot the focus read comes from.
    world.borrow_mut().fail_focused_window = true;
    assert!(
        host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize),
        "a stale AX focus read must not hand the chord to the app"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        },
        "the engine Focus Owner still names the managed target"
    );
}

#[test]
fn maximize_refused_target_is_retried_by_the_next_dirty_reconcile_without_readback_writes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    let settled_writes_before = world.borrow().writes;

    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_ne!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the refused maximize write must not be recorded as applied"
    );
    assert!(
        host.spaces.parks_real_window(WindowId(2)),
        "the rest of the Space still moves to its maximize parking positions"
    );
    let interactive_after_entry = world.borrow().interactive_writes;
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the failed maximize write remains on the interactive path"
    );

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the dirty reconcile retries the same idempotent maximize target"
    );
    assert!(
        world.borrow().interactive_writes > interactive_after_entry,
        "the retry uses the interactive write path"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the retry must not switch to the settled layout/readback path"
    );
}

#[test]
fn maximize_exit_restores_a_parked_window_even_if_its_subrole_later_reads_as_a_dialog() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let window_id = WindowId(37);
    let frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(window_id);
    live.frame = Some(frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(window_id, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(window_id, frame);

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    host.on_tick();

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the standard window is parked while Maximize is active: {parked:?}"
    );
    assert!(
        host.spaces.parks_real_window(window_id),
        "the accepted park is recorded in Layout Memory"
    );

    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let restored = world.borrow().frames[&window_id];
    assert!(
        spool_domain::frame_is_visible(restored, &[display]),
        "exit pulls the already-parked window back even after its subrole changed: {restored:?}"
    );
    assert!(
        !host.spaces.parks_real_window(window_id),
        "exit leaves no residual offscreen park effect"
    );
}
