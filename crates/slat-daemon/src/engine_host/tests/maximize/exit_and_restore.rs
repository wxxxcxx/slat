//! Leaving Maximize: restoring parked neighbours under readback pressure.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(2)),
        "the neighbour is parked"
    );

    let visible_frame = host.target_display().unwrap().visible_frame;
    let (expected_one, expected_two) = {
        let tree = current_view(&host.spaces).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        (
            layouts[&tree.find_leaf(LogicalWindowId(1)).unwrap().0],
            layouts[&tree.find_leaf(LogicalWindowId(2)).unwrap().0],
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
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
        !host.spaces.parks_real_window(LogicalWindowId(2)),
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
        host_with_state_components(stand_ins.clone().into(), Box::new(TestInteraction));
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.spaces).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(LogicalWindowId(1)).unwrap().0]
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    let parked = world.borrow().frames[&WindowId(1)];
    assert!(
        !slat_platform_api::legacy::frame_is_visible(parked, &[display]),
        "the constrained target is parked offscreen: {parked:?}"
    );
    assert!(
        !slat_platform_api::legacy::rectangles_within_tolerance(slot, parked),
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
            .any(|(window_id, rect, _)| *window_id == LogicalWindowId(1)
                && slat_platform_api::legacy::rectangles_within_tolerance(slot, *rect)),
        "the cover takes the slot the real window cannot occupy"
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(1)),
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_windows = true;
    world.borrow_mut().fail_windows_until_snapshot_ensured = true;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    assert!(
        host.layout_deferred(),
        "an unverified exit must report the deferral instead of claiming it landed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(slat_engine::DirtyReason::LayoutFactsUnreadable)),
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    // The application ignores the requested geometry and reports a different
    // frame to the window server.
    world.borrow_mut().clamp_frames_to = Some(Rect::new(0.0, 25.0, 200.0, 200.0));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    assert!(
        !host.layout_deferred(),
        "an accepted write whose frame trails must not be reported as deferred"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(slat_engine::DirtyReason::LayoutFactsUnreadable)),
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    // The exit invalidated the AX snapshot the focus read comes from.
    world.borrow_mut().fail_focused_window = true;
    assert!(
        host.hotkey_should_consume(slat_platform_api::legacy::HotkeyAction::Maximize),
        "a stale AX focus read must not hand the chord to the app"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        },
        "the engine Focus Owner still names the managed target"
    );
}

#[test]
fn maximize_refused_target_is_retried_by_the_next_dirty_reconcile_without_readback_writes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    let target = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    let settled_writes_before = world.borrow().writes;

    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    assert_ne!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the refused maximize write must not be recorded as applied"
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(2)),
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
        Some(&target),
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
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

    // A new standard window joining the Space ends Maximize.
    assert_eq!(host.spaces.maximize_target(), None);
    // Pressing again re-enters on the still-focused target and parks window 37.
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&window_id];
    assert!(
        !slat_platform_api::legacy::frame_is_visible(parked, &[display]),
        "the standard window is parked while Maximize is active: {parked:?}"
    );
    assert!(
        host.spaces
            .parks_real_window(legacy_surface_to_logical(window_id)),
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    let restored = world.borrow().frames[&window_id];
    assert!(
        slat_platform_api::legacy::frame_is_visible(restored, &[display]),
        "exit pulls the already-parked window back even after its subrole changed: {restored:?}"
    );
    assert!(
        !host
            .spaces
            .parks_real_window(legacy_surface_to_logical(window_id)),
        "exit leaves no residual offscreen park effect"
    );
}

/// Item #167 (exit): leaving Monocle hands the visible motion to the target's
/// cover instead of teleporting it. The real window parks instantly behind the
/// cover, the cover flies from the frame the user sees to the restored slot,
/// and — because that slot cannot hold the window — it stays there as the
/// resident proxy with no real-window landing.
#[test]
fn maximize_exit_hands_a_covered_targets_motion_to_its_cover() {
    let stand_ins = RecordingEngineStandIns::default();
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            layout_transition_animation: true,
            layout_transition_duration_ms: 300,
            ..LayoutConfig::default()
        },
        stand_ins.clone().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.spaces).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(LogicalWindowId(1)).unwrap().0]
    };
    // The cover the entry started is the platform's own window: its frame is
    // the fact that says the user is looking at a cover, not the real one.
    stand_ins
        .frames
        .borrow_mut()
        .insert(LogicalWindowId(1), display);

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    // The cover owns the visible motion: the real window has already parked
    // behind it, and the timeline runs from the frame the user saw to the slot.
    let parked = world.borrow().frames[&WindowId(1)];
    assert!(
        is_offscreen(parked, &[display]),
        "the real window parks behind its cover: {parked:?}"
    );
    let animation = host
        .stand_in_frame_animation(LogicalWindowId(1))
        .expect("the cover owns the exit's visible motion");
    assert_eq!(
        animation.target, slot,
        "the cover flies to the restored slot"
    );
    assert_eq!(
        animation.origin, display,
        "the cover starts where the user saw it"
    );

    // The endpoint keeps the cover: the slot cannot hold the real window, so
    // there is no identity switch and the park effect stays recorded.
    settle_frame_animations(&mut host);
    assert_eq!(
        stand_ins
            .stand_in_frames
            .borrow()
            .iter()
            .rev()
            .find(|(window_id, _)| *window_id == LogicalWindowId(1))
            .map(|(_, frame)| *frame),
        Some(slot),
        "the cover's last frame is the restored slot"
    );
    assert!(
        is_offscreen(world.borrow().frames[&WindowId(1)], &[display]),
        "no landing writes the real window onto a slot it cannot occupy"
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(1)),
        "the cover stays as the resident proxy"
    );
    assert!(
        !host.has_frame_animation_for(WindowId(1)),
        "the timeline ends with the cover"
    );
}

/// Item #167 (exit), the case the owner reported: the Monocle target is
/// currently presented by a cover. Its restore keeps the visible motion on
/// that cover and hands the identity over only when the cover has arrived —
/// write first, dismiss second, exactly like the swap's cover leg.
#[test]
fn maximize_exit_lands_the_real_window_on_its_covers_endpoint() {
    let stand_ins = RecordingEngineStandIns::default();
    let events = stand_ins.events.clone();
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: slat_platform_api::legacy::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            layout_transition_animation: true,
            layout_transition_duration_ms: 300,
            ..LayoutConfig::default()
        },
        stand_ins.clone().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    world.borrow_mut().events = events.clone();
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
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.spaces).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(LogicalWindowId(1)).unwrap().0]
    };
    // The target the user is looking at is a cover over the real window: the
    // platform reports its frame and it is the presented stand-in.
    stand_ins
        .frames
        .borrow_mut()
        .insert(LogicalWindowId(1), display);
    host.standins
        .present(LogicalWindowId(1), display, StandInContent::Snapshot(None));
    events.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );
    let exit_events = events.borrow().clone();
    assert!(
        !exit_events.iter().any(|event| event == "write:1"),
        "the exit pass writes no real frame: the cover flies first: {exit_events:?}"
    );
    assert!(
        !exit_events.iter().any(|event| event == "dismiss:1"),
        "the cover stays until its endpoint: {exit_events:?}"
    );
    let animation = host
        .stand_in_frame_animation(LogicalWindowId(1))
        .expect("the cover owns the restore timeline");
    assert_eq!(animation.origin, display);
    assert_eq!(
        animation.target, slot,
        "the cover flies to the restored slot"
    );

    settle_frame_animations(&mut host);
    let landed = events.borrow().clone();
    let write = landed
        .iter()
        .position(|event| event == "write:1")
        .expect("the endpoint writes the real window");
    let dismiss = landed
        .iter()
        .position(|event| event == "dismiss:1")
        .expect("the endpoint dismisses the cover");
    assert!(
        write < dismiss,
        "the identity switch follows the accepted write: {landed:?}"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&slot));
    assert!(!host.spaces.parks_real_window(LogicalWindowId(1)));
    assert!(!host.has_frame_animation_for(WindowId(1)));
}
