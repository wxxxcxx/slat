//! Ticket 04: the generic degradation of a frame animation whose window
//! refuses the write, clamps the size through every bounded repair, or cannot
//! have its visual frame read. Each class stops the timeline, lands the target
//! once, and reports one bounded diagnostic naming the reason.

use super::frame_animator::{animated_host, animated_report, axes_to, rect};
use super::*;
use crate::engine_host::frame_animator::{
    DEGRADATION_REPEAT_REPORT_EVERY, FrameAnimator, FrameDegradation,
};
use spool_domain::WriteAxes;

/// Ticket 04: a refused frame write stops the timeline at once instead of
/// spinning it. The window gets one landing write (also refused — the bound is
/// a count, not a retry hope) and exactly one diagnostic naming the refusal.
#[test]
fn a_refused_frame_write_stops_lands_once_and_reports_once() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().reject_writes_for = Some(id);
    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );

    host.advance_frame_animations(now + Duration::from_millis(10));
    assert!(
        !host.frame_animator.owns(id),
        "one refused frame ends the timeline"
    );
    let attempts = axes_to(&world, id);
    assert_eq!(
        attempts.len(),
        2,
        "the refused frame plus one landing write, never a retry loop: {attempts:?}"
    );
    assert_eq!(
        attempts.last(),
        Some(&WriteAxes::Full),
        "the landing is one whole-frame write"
    );
    let stored = world.borrow().frames.get(&id).copied();
    assert_eq!(
        stored,
        Some(from),
        "a refused landing leaves the live frame where the last accepted write put it"
    );

    for step in 1..=10 {
        host.advance_frame_animations(now + Duration::from_millis(10 + step * 20));
    }
    assert_eq!(
        axes_to(&world, id).len(),
        attempts.len(),
        "a degraded window writes nothing further"
    );
    let events = host.desktop_diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1, "one bounded line: {events:?}");
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("write-refused")
    );
    assert_eq!(
        degraded[0].fields.get("landing").map(String::as_str),
        Some("refused"),
        "the line records that the landing was refused too"
    );
    assert!(
        degraded[0].fields.contains_key("landingError"),
        "the landing failure stays visible: {:?}",
        degraded[0].fields
    );
    assert_eq!(
        degraded[0].fields.get("requested").map(String::as_str),
        Some(format!("{to:?}").as_str())
    );
}

/// Ticket 04: a window whose size limits clamp every write is not animated
/// forever. The bounded repair runs first, then the timeline degrades: the
/// window lands on the closest reachable frame and reports the size limits once.
#[test]
fn a_clamped_window_degrades_after_the_bounded_repair_and_reports_once() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 600.0, 450.0);
    let clamped = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().clamp_frames_to = Some(clamped);
    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );

    let mut ticks = 0;
    while host.frame_animator.owns(id) && ticks < 24 {
        host.advance_frame_animations(now + Duration::from_millis(10 + ticks * 20));
        ticks += 1;
    }
    assert!(
        !host.frame_animator.owns(id),
        "the clamped window leaves the timeline instead of looping after {ticks} ticks"
    );
    let events = host.desktop_diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1, "one bounded line: {events:?}");
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("clamped")
    );
    assert_eq!(
        degraded[0].fields.get("observed").map(String::as_str),
        Some(format!("{clamped:?}").as_str())
    );
    assert_eq!(
        world.borrow().frames.get(&id).copied(),
        Some(clamped),
        "the degradation lands the closest reachable frame"
    );
    let after_degrade = axes_to(&world, id).len();
    for step in 1..=10 {
        host.advance_frame_animations(now + Duration::from_millis(600 + step * 20));
    }
    assert_eq!(
        axes_to(&world, id).len(),
        after_degrade,
        "no further frame is written after the degradation"
    );
}

/// Ticket 04: an unreadable WindowServer frame does not hang the end check.
/// The timeline stops, the target is written once, and the missing fact is
/// reported once with its own reason.
#[test]
fn an_unreadable_visual_frame_degrades_the_end_check_and_lands_once() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().window_server_unreadable.insert(id);
    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );

    let mut ticks = 0;
    while host.frame_animator.owns(id) && ticks < 24 {
        host.advance_frame_animations(now + Duration::from_millis(step_millis(ticks)));
        ticks += 1;
    }
    assert!(
        !host.frame_animator.owns(id),
        "an unreadable frame ends the timeline after {ticks} ticks"
    );
    let events = host.desktop_diagnostics.0.borrow().clone();
    let degraded = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(degraded.len(), 1, "one bounded line: {events:?}");
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("unreadable")
    );
    assert_eq!(
        degraded[0].fields.get("landing").map(String::as_str),
        Some("written")
    );
    assert_eq!(
        degraded[0].fields.get("observed"),
        None,
        "a missing fact is not guessed"
    );
    assert_eq!(
        world.borrow().frames.get(&id).copied(),
        Some(to),
        "the landing write still places the target"
    );
    let after_degrade = axes_to(&world, id).len();
    for step in 1..=10 {
        host.advance_frame_animations(now + Duration::from_millis(600 + step * 20));
    }
    assert_eq!(
        axes_to(&world, id).len(),
        after_degrade,
        "no further frame is written after the degradation"
    );
}

fn step_millis(ticks: usize) -> u64 {
    10 + ticks as u64 * 20
}

/// Ticket 04: failing windows degrade independently. One clamped and one
/// unreadable window both stop and land; the healthy window in the same tick
/// still finishes on its target.
#[test]
fn failing_windows_degrade_without_blocking_each_other() {
    let (mut host, world) = animated_host();
    let clamped_id = WindowId(1);
    let unreadable_id = WindowId(2);
    let healthy_id = WindowId(3);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    for id in [clamped_id, unreadable_id, healthy_id] {
        world.borrow_mut().frames.insert(id, from);
    }
    world.borrow_mut().clamp_frames_to = None;
    world.borrow_mut().window_server_frames.clear();
    world
        .borrow_mut()
        .window_server_unreadable
        .insert(unreadable_id);
    let reports = [
        (clamped_id, Some(from)),
        (unreadable_id, None),
        (healthy_id, None),
    ];
    for (id, stuck) in reports {
        world.borrow_mut().write_axes.clear();
        host.register_frame_animations(
            &animated_report(id, from, to),
            space,
            false,
            &BTreeSet::new(),
            now,
        );
        if let Some(stuck) = stuck {
            // The clamped window accepts the size it is given and keeps its
            // own smaller frame: every readback disagrees with the target.
            world.borrow_mut().window_server_frames.insert(id, stuck);
        }
    }

    let mut ticks = 0;
    while (!host.frame_animator.is_empty()) && ticks < 24 {
        host.advance_frame_animations(now + Duration::from_millis(step_millis(ticks)));
        ticks += 1;
    }
    assert!(
        host.frame_animator.is_empty(),
        "every timeline ends inside the bound after {ticks} ticks"
    );
    let events = host.desktop_diagnostics.0.borrow().clone();
    let reasons = events
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .map(|event| {
            (
                event.fields.get("window").cloned(),
                event.fields.get("reason").cloned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reasons.len(),
        2,
        "each failing window reports its own reason once: {events:?}"
    );
    assert!(reasons.contains(&(Some("1".into()), Some("clamped".into()))));
    assert!(reasons.contains(&(Some("2".into()), Some("unreadable".into()))));
    assert_eq!(
        world.borrow().frames.get(&healthy_id).copied(),
        Some(to),
        "the healthy window still lands its target exactly"
    );
}

/// Ticket 04's bounded diagnostic: one line per failure class, and a repeated
/// failure of the same class re-reports only on its gate. A success, a class
/// change and a window leaving management each start a fresh episode.
#[test]
fn a_repeat_degradation_reports_once_then_on_its_gate() {
    let id = WindowId(1);
    let mut animator = FrameAnimator::default();
    assert_eq!(
        animator.note_degradation(id, FrameDegradation::Unreadable),
        Some(0),
        "the first failure of a class reports"
    );
    for repeat in 1..DEGRADATION_REPEAT_REPORT_EVERY {
        assert_eq!(
            animator.note_degradation(id, FrameDegradation::Unreadable),
            None,
            "repeat {repeat} is suppressed"
        );
    }
    assert_eq!(
        animator.note_degradation(id, FrameDegradation::Unreadable),
        Some(DEGRADATION_REPEAT_REPORT_EVERY),
        "the gate re-reports a window stuck in one class"
    );
    assert_eq!(
        animator.note_degradation(id, FrameDegradation::Clamped),
        Some(0),
        "a different class is a new episode and reports at once"
    );
    animator.clear_degradation(id);
    assert_eq!(
        animator.note_degradation(id, FrameDegradation::Clamped),
        Some(0),
        "a successful animation clears the episode"
    );
    animator.retain_degradations(&BTreeSet::new());
    assert!(
        animator.degraded.is_empty(),
        "a window that left management carries no episode"
    );
}
