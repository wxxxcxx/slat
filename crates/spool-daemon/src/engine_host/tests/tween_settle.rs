//! The tween settle check (Item #145 ticket 3, ADR-0044 Amendment 6):
//!
//! - an expired animation guard marks one background reconcile and is cleared;
//! - a WindowServer frame that agrees with the target writes nothing;
//! - a frame that missed one axis rewrites that axis alone, still instantly;
//! - a frame that is unreadable is a missing fact: no write, no clamp streak;
//! - a frame that keeps missing runs out through the bounded clamp retry.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::WriteAxes;

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

const TWEENED: WindowId = WindowId(1);

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// A started host whose first pass placed the fixture's tiled windows.
fn settled_host() -> (Host, Rc<RefCell<TestWorld>>, TestDiagnostics) {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

/// Arm the animation guard for the fixture window with a deadline that has
/// already passed, so the next tick's scan takes it.
fn arm_expired_exemption(host: &mut Host) {
    host.spaces
        .current_layout_memory_mut()
        .expect("the fixture Space has layout memory")
        .arm_animation_guard(legacy_surface_to_logical(TWEENED), Instant::now());
}

fn writes_of(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> usize {
    world
        .borrow()
        .write_axes
        .iter()
        .filter(|(id, _)| *id == window_id)
        .count()
}

fn axes_of_last_write(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> Option<WriteAxes> {
    world
        .borrow()
        .write_axes
        .iter()
        .rev()
        .find(|(id, _)| *id == window_id)
        .map(|(_, axes)| *axes)
}

fn target_frame(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> Rect {
    world.borrow().frames[&window_id]
}

/// a. The expiry scan consumes the exemption and asks for one background pass.
#[test]
fn an_expired_animation_guard_is_cleared_and_marks_one_settle_check() {
    let (mut host, world, diagnostics) = settled_host();
    arm_expired_exemption(&mut host);
    let writes_before = writes_of(&world, TWEENED);

    host.on_tick();

    assert!(
        host.spaces
            .current_layout_memory_mut()
            .expect("the fixture Space has layout memory")
            .animation_guard_until(legacy_surface_to_logical(TWEENED))
            .is_none(),
        "the expiry scan removes the deadline it took"
    );
    let events = diagnostics.0.borrow();
    let check = events
        .iter()
        .find(|event| event.message == "tween settle check")
        .unwrap_or_else(|| panic!("the settle check reports itself: {events:?}"));
    assert_eq!(check.fields.get("count").map(String::as_str), Some("1"));
    // The mark reaches the pass as `DirtyReason::TweenSettleCheck`; a
    // background pass never begins a layout animation, so the only write this
    // tick could issue would be an instant one.
    let reasons = events
        .iter()
        .filter(|event| event.message == "engine loop reconcile")
        .map(|event| event.fields.get("reasons").cloned().unwrap_or_default())
        .any(|reasons| reasons.contains("TweenSettleCheck"));
    assert!(
        reasons,
        "the pass runs on the settle-check mark: {events:?}"
    );
    let animated = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.starts_with("animated-write:1"))
        .count();
    assert_eq!(
        animated, 0,
        "a background pass never writes with tween intent"
    );
    assert_eq!(
        writes_of(&world, TWEENED),
        writes_before,
        "a frame that landed needs no corrective write"
    );
}

/// b. A WindowServer frame that agrees with the target writes nothing.
#[test]
fn a_settled_tween_that_landed_writes_nothing() {
    let (mut host, world, _) = settled_host();
    let target = target_frame(&world, TWEENED);
    world
        .borrow_mut()
        .window_server_frames
        .insert(TWEENED, target);
    let writes_before = writes_of(&world, TWEENED);

    arm_expired_exemption(&mut host);
    host.on_tick();

    assert_eq!(
        writes_of(&world, TWEENED),
        writes_before,
        "an agreeing compositor frame settles the window instead of rewriting it"
    );
}

/// c. Only the origin missed: one instant write, position axis alone.
#[test]
fn a_tween_that_missed_only_its_origin_rewrites_the_position_axis() {
    let (mut host, world, _) = settled_host();
    let target = target_frame(&world, TWEENED);
    let drifted = rect(
        target.origin.x + 40.0,
        target.origin.y,
        target.size.width,
        target.size.height,
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(TWEENED, drifted);
    let writes_before = writes_of(&world, TWEENED);

    arm_expired_exemption(&mut host);
    host.on_tick();

    assert_eq!(
        writes_of(&world, TWEENED),
        writes_before + 1,
        "one corrective write per settle check"
    );
    assert_eq!(
        axes_of_last_write(&world, TWEENED),
        Some(WriteAxes::PositionOnly)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "write:1"),
        "the corrective write keeps instant intent: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:1")),
        "the corrective write never re-arms a tween: {events:?}"
    );
}

/// d. Only the size missed: one write on the size axis.
#[test]
fn a_tween_that_missed_only_its_size_rewrites_the_size_axis() {
    let (mut host, world, _) = settled_host();
    let target = target_frame(&world, TWEENED);
    let drifted = rect(
        target.origin.x,
        target.origin.y,
        target.size.width + 120.0,
        target.size.height,
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(TWEENED, drifted);
    let writes_before = writes_of(&world, TWEENED);

    arm_expired_exemption(&mut host);
    host.on_tick();

    assert_eq!(writes_of(&world, TWEENED), writes_before + 1);
    assert_eq!(
        axes_of_last_write(&world, TWEENED),
        Some(WriteAxes::SizeOnly)
    );
}

/// e. Both axes missed: one whole-frame write.
#[test]
fn a_tween_that_missed_both_axes_rewrites_the_whole_frame() {
    let (mut host, world, _) = settled_host();
    let target = target_frame(&world, TWEENED);
    let drifted = rect(
        target.origin.x - 40.0,
        target.origin.y + 30.0,
        target.size.width + 120.0,
        target.size.height - 60.0,
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(TWEENED, drifted);
    let writes_before = writes_of(&world, TWEENED);

    arm_expired_exemption(&mut host);
    host.on_tick();

    assert_eq!(writes_of(&world, TWEENED), writes_before + 1);
    assert_eq!(axes_of_last_write(&world, TWEENED), Some(WriteAxes::Full));
}

/// f. An unreadable compositor frame is a missing fact, not a disagreement;
/// a frame that keeps missing stops after the bounded clamp retry.
#[test]
fn an_unreadable_frame_never_writes_and_a_persistent_miss_stops_after_four_checks() {
    let (mut host, world, diagnostics) = settled_host();
    world.borrow_mut().window_server_unreadable.insert(TWEENED);
    let writes_before = writes_of(&world, TWEENED);

    for _ in 0..2 {
        arm_expired_exemption(&mut host);
        host.on_tick();
    }
    assert_eq!(
        writes_of(&world, TWEENED),
        writes_before,
        "an unreadable compositor frame keeps judging by the AX snapshot"
    );

    // Now the compositor answers, and keeps answering with the same frame that
    // missed: every check starts from the exemption's expiry again.
    let target = target_frame(&world, TWEENED);
    let drifted = rect(
        target.origin.x + 40.0,
        target.origin.y + 20.0,
        target.size.width,
        target.size.height,
    );
    {
        let mut world = world.borrow_mut();
        world.window_server_unreadable.remove(&TWEENED);
        world.window_server_frames.insert(TWEENED, drifted);
    }
    for _ in 0..4 {
        arm_expired_exemption(&mut host);
        host.on_tick();
    }

    let events = diagnostics.0.borrow();
    let clamps = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        clamps.len(),
        1,
        "the fourth identical miss is the one terminal clamp report: {events:?}"
    );
    assert_eq!(
        clamps[0].fields.get("retryStreak").map(String::as_str),
        Some("4")
    );
    assert_eq!(
        writes_of(&world, TWEENED),
        writes_before + 3,
        "three corrective writes, then the bounded retry stops"
    );
}
