//! Item 214: cross-Space command moves seed background pre-layout and run
//! visible reflows through the Command stand-in animation origin.

use super::super::frame_animator::frame_config;
use super::super::*;
use slat_platform_api::legacy::{LogicalWindowId, Reach, SpaceId, WriteKind};

fn animated_command_host(
    standins: RecordingEngineStandIns,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics) = host_with_state_and_config(
        frame_config(),
        standins.into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    (host, world, diagnostics)
}

#[test]
fn moving_to_a_background_space_animates_source_and_prelayouts_target_next_tick() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = animated_command_host(standins);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    diagnostics.0.borrow_mut().clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "layout transitions begun"),
        "source Space reflow uses the Command animation origin: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.bg_pipeline.is_dirty(SpaceId(8)),
        "the target background Space is marked dirty"
    );
    let seeded = host
        .bg_pipeline
        .hydrated_facts(SpaceId(8), WindowId(1))
        .expect("moved window AX facts are seeded into background discovery");
    assert_eq!(seeded.title.as_deref(), Some("Synthetic"));
    host.drain_background_space_layout();
    assert!(
        !world.borrow().off_space_writes.contains(&WindowId(1)),
        "background pre-layout yields while the foreground transition runs"
    );

    settle_frame_animations(&mut host);
    world.borrow_mut().write_intents.clear();
    world.borrow_mut().off_space_writes.clear();
    host.on_tick();

    assert!(
        !host.bg_pipeline.has_any_dirty(),
        "the target Space was pre-laid out"
    );
    let state = world.borrow();
    assert!(
        state.off_space_writes.contains(&WindowId(1)),
        "target background Space is pre-laid out next tick: {:?}",
        state.off_space_writes
    );
    assert!(state.write_intents.iter().any(|(id, intent)| {
        *id == WindowId(1)
            && matches!(
                intent.kind,
                WriteKind::Place {
                    reach: Reach::OffSpace,
                    ..
                }
            )
    }));
    drop(state);
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "background Space pre-layout applied"
            && event.fields.get("space").map(String::as_str) == Some("8")),
        "pre-layout success records a bounded Notice: {:?}",
        diagnostics.0.borrow()
    );
}

fn presented_window_one_world(
    standins: RecordingEngineStandIns,
    move_succeeds: bool,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = animated_command_host(standins.clone());
    {
        let mut state = world.borrow_mut();
        state.displays = vec![single_display_with_spaces(7, 8)];
        state.limits.insert(
            WindowId(1),
            WindowLimits {
                min_width: Some(1_500.0),
                min_height: Some(1_200.0),
                ..WindowLimits::unconstrained()
            },
        );
    }
    host.start();
    host.sync_visible_spaces(true);
    assert!(
        standins.presented_windows().contains(&LogicalWindowId(1)),
        "window 1 starts as a snapshot proxy with a presented stand-in"
    );
    *standins.space_move_succeeds.borrow_mut() = move_succeeds;
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    (host, world, diagnostics)
}

#[test]
fn moving_a_proxied_window_reuses_its_standin_without_retire() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, _diagnostics) = presented_window_one_world(standins.clone(), true);
    standins.space_move_calls.borrow_mut().clear();
    standins.events.borrow_mut().clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        standins.space_move_calls.borrow().as_slice(),
        &[(LogicalWindowId(1), SpaceId(8))],
        "a command move tries the direct stand-in move first"
    );
    assert!(
        standins
            .events
            .borrow()
            .iter()
            .all(|event| event != "retire:1"),
        "a successful direct move never retires the stand-in: {:?}",
        standins.events.borrow()
    );
}

#[test]
fn failed_direct_standin_move_falls_back_to_retire_and_pending_rebuild() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, _diagnostics) = presented_window_one_world(standins.clone(), false);
    standins.space_move_calls.borrow_mut().clear();
    standins.events.borrow_mut().clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        standins.space_move_calls.borrow().as_slice(),
        &[(LogicalWindowId(1), SpaceId(8))]
    );
    assert!(
        standins
            .events
            .borrow()
            .iter()
            .any(|event| event == "retire:1"),
        "the failed direct move retires the stand-in: {:?}",
        standins.events.borrow()
    );
    assert_eq!(
        host.standins.pending_rebuild_target(LogicalWindowId(1)),
        Some(SpaceId(8)),
        "the background target queues a PendingRebuild"
    );
}

#[test]
fn follow_move_switches_with_command_origin_animation() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = animated_command_host(standins);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    diagnostics.0.borrow_mut().clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "layout transitions begun"),
        "follow switch lays out the target Space with the Command origin: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn follow_move_marks_vacated_source_space_dirty_and_reflows_remaining_window() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = animated_command_host(standins);
    let display = single_display_with_spaces(7, 8);
    let full_frame = display.visible_frame;
    world.borrow_mut().displays = vec![display];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();

    let half_before = world.borrow().frames[&WindowId(2)];
    assert!(
        half_before.size.width < full_frame.size.width,
        "window 2 starts sharing Space 7 with window 1"
    );

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert!(
        host.bg_pipeline.is_dirty(SpaceId(7)),
        "vacated source Space 7 is marked dirty for background pre-layout"
    );
    assert!(
        host.bg_pipeline
            .hydrated_facts(SpaceId(7), WindowId(2))
            .is_some(),
        "remaining window 2 AX facts are seeded for Space 7 pre-layout"
    );

    settle_frame_animations(&mut host);
    world.borrow_mut().off_space_writes.clear();
    host.on_tick();

    assert!(
        !host.bg_pipeline.is_dirty(SpaceId(7)),
        "Space 7 background pre-layout ran"
    );
    let state = world.borrow();
    assert!(
        state.off_space_writes.contains(&WindowId(2)),
        "remaining window 2 was reflowed off-Space: {:?}",
        state.off_space_writes
    );
    assert!(
        state.frames[&WindowId(2)].size.width > half_before.size.width * 1.5,
        "window 2 expands to fill the vacated slot on Space 7: before={half_before:?} after={:?}",
        state.frames[&WindowId(2)]
    );
}

#[test]
fn follow_move_animates_existing_window_on_target_space_to_make_room() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = animated_command_host(standins.clone());
    let display = single_display_with_spaces(7, 8);
    let full_frame = display.visible_frame;
    {
        let mut state = world.borrow_mut();
        state.displays = vec![display];
        let mut w3 = live_window(WindowId(3));
        w3.frame = Some(full_frame);
        w3.window.cg_bounds = Some(full_frame);
        state.windows.push(w3);
        state
            .limits
            .insert(WindowId(3), WindowLimits::unconstrained());
        state.frames.insert(WindowId(3), full_frame);
        state.spaces.insert(WindowId(3), vec![SpaceId(8)]);
    }
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    diagnostics.0.borrow_mut().clear();
    standins.stand_in_animations.borrow_mut().clear();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        true,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert!(
        standins
            .stand_in_animations
            .borrow()
            .iter()
            .any(|(id, _, _)| *id == LogicalWindowId(3)),
        "existing window 3 on target Space 8 must animate to make room: anims={:?} diags={:?}",
        standins.stand_in_animations.borrow(),
        diagnostics.0.borrow()
    );
}

/// Item 214: a Space move invalidates the AX snapshot before post-move reads
/// can succeed. The command path must capture the window's AX facts before the
/// move and seed them regardless of the invalidated live read.
#[test]
fn background_move_seeds_pre_captured_facts_when_live_read_is_invalidated() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) = animated_command_host(standins);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();
    diagnostics.0.borrow_mut().clear();
    // Every live read after `move_windows_to_space` answers the same
    // `Unavailable("AX window snapshot was invalidated")` production returns.
    world.borrow_mut().fail_live_after_space_move = true;

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    let seeded = host
        .bg_pipeline
        .hydrated_facts(SpaceId(8), WindowId(1))
        .expect("pre-captured AX facts are seeded into the target Space");
    assert_eq!(seeded.title.as_deref(), Some("Synthetic"));
    assert!(
        diagnostics.0.borrow().iter().all(|event| !event
            .fields
            .values()
            .any(|value| value.contains("AX window snapshot was invalidated"))),
        "the move does not report the invalidated snapshot: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn moved_window_without_ax_min_seeds_desktop_size_limits() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = animated_command_host(standins);
    {
        let mut state = world.borrow_mut();
        state.displays = vec![single_display_with_spaces(7, 8)];
        state.limits.insert(
            WindowId(1),
            WindowLimits::from_sizes(
                Some(slat_platform_api::legacy::Size::new(626.0, 469.0)),
                None,
            ),
        );
        state.off_space_facts.insert(
            (ProcessId(9), WindowId(1)),
            slat_platform_api::legacy::OffSpaceWindowFacts {
                role: Some("AXWindow".into()),
                subrole: Some("AXStandardWindow".into()),
                min_size: None,
                max_size: None,
                title: Some("Synthetic".into()),
                frame: Some(Rect::new(0.0, 0.0, 1055.0, 1025.0)),
                has_titlebar: true,
                is_resizable: true,
                is_minimized: false,
                is_full_screen: false,
            },
        );
    }
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let _ = host.scheduler.take_for_tick();

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    let seeded = host
        .bg_pipeline
        .hydrated_facts(SpaceId(8), WindowId(1))
        .expect("moved window facts are seeded into the target Space");
    assert_eq!(
        seeded.min_size,
        Some(slat_platform_api::legacy::Size::new(626.0, 469.0)),
        "missing AX min is filled from desktop SkyLight limits"
    );
}
