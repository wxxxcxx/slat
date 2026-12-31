//! Floating geometry writes: refusals, clamps, subpoint moves and resize.

use super::super::*;

#[test]
fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let moved = host
        .move_floating(FocusDirection::Right)
        .expect("a focused float accepts a move");
    assert_eq!(moved, GeometryOutcome::Applied);
    let after_move = world.borrow().frames[&id];
    assert_eq!(
        after_move.origin.x,
        before.origin.x + slat_platform_api::legacy::MOVE_STEP
    );
    assert_eq!(after_move.origin.y, before.origin.y);

    let resized = host
        .resize_floating(FocusDirection::Down)
        .expect("a focused float accepts a resize");
    assert_eq!(resized, GeometryOutcome::Applied);
    let after_resize = world.borrow().frames[&id];
    assert_eq!(
        after_resize.size.height,
        after_move.size.height + slat_platform_api::legacy::RESIZE_STEP
    );
}

#[test]
fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
    let (mut host, world, diagnostics, id) = host_with_dialog();
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Refused)
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "floating geometry write refused"
            && event.fields.get("window") == Some(&id.0.to_string())
    }));
}

#[test]
fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let clamped = Rect::new(
        before.origin.x + 10.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().clamp_frames_to = Some(clamped);
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Clamped(clamped))
    );
}

#[test]
fn floating_move_reports_no_focus_refusal_and_unreadable_geometry_without_writes() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().writes = 0;
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    host.note_focus_event(None);
    world.borrow_mut().focused_window = None;
    host.note_focus_event(None);
    world.borrow_mut().focused_now = None;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    assert_eq!(world.borrow().writes, 0);

    let (mut host, world, _, id) = host_with_dialog();
    let truth = layout_truth_snapshot(&host);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = false;
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world.borrow_mut().fail_live_window_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
    world.borrow_mut().fail_live_window_for = None;
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = true;
    world.borrow_mut().frames.remove(&id);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = None;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
}

#[test]
fn floating_move_reports_clamping_and_still_writes_the_target_once() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.move_floating_by(1_000.0, 0.0),
        FloatingMoveOutcome::Clamped(Rect::new(600.0, 200.0, 400.0, 300.0))
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id].size, before.size);
}

#[test]
fn floating_move_reports_a_platform_clamp_from_the_observed_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let actual = Rect::new(350.0, 200.0, 400.0, 300.0);
    world.borrow_mut().writes = 0;
    world.borrow_mut().clamp_frames_to = Some(actual);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Clamped(actual)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id], actual);
}

#[test]
fn floating_move_fails_when_the_target_becomes_unreadable_after_the_write() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_live_after_write_for = Some(id);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 1);
    assert!(
        host.write_is_pending(id),
        "a potentially applied write is submitted for settlement even when readback failed"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a failed floating readback leaves no Dirty Mark"
    );
}

#[test]
fn subpoint_floating_moves_write_once_and_oversized_windows_keep_their_display() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(0.5, -0.25),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(
        world.borrow().frames[&id],
        Rect::new(
            before.origin.x + 0.5,
            before.origin.y - 0.25,
            before.size.width,
            before.size.height,
        )
    );

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = Some(Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(3_000.0, -3_000.0),
        FloatingMoveOutcome::Clamped(Rect::new(960.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Clamped(Rect::new(936.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(world.borrow().writes, 2);
}

#[test]
fn a_zero_floating_move_is_a_noop_and_a_platform_refusal_is_an_outcome() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(0.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(world.borrow().frames[&id], before);

    world.borrow_mut().fail_displays = false;
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
}
