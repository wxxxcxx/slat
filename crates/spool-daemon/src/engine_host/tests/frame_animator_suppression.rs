//! The Frame Animation timeline's own-animation suppression (Item #166).
//!
//! The engine interpolates every frame itself, so the target application's
//! `AXEnhancedUserInterface` must be off for the whole timeline — not toggled
//! per frame — and must come back on every exit path. These tests lock the
//! scope's shape against the fake writer: open when the timeline starts, stay
//! open across frames and retargets, close on completion and on interruption.

use super::frame_animator::{animated_host, animated_report, rect};
use super::*;
use std::time::{Duration, Instant};

/// Every frame-timeline suppression scope the engine opened or closed, in
/// order: `(window, open?)`.
fn timeline_scopes(world: &Rc<RefCell<TestWorld>>) -> Vec<(WindowId, bool)> {
    world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter_map(|event| {
            let (label, id) = event.split_once(':')?;
            let id = WindowId(id.parse().ok()?);
            match label {
                "timeline-open" => Some((id, true)),
                "timeline-close" => Some((id, false)),
                _ => None,
            }
        })
        .collect()
}

/// The timeline, not the frame, owns the application's own-animation
/// suppression (Item #166): one scope opens when the timeline starts and
/// closes when it ends, whatever the number of frames in between.
#[test]
fn a_frame_timeline_opens_one_suppression_scope_and_closes_it_at_its_end() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true)],
        "the timeline opens exactly one suppression scope"
    );

    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id), "the timeline ended");
    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true), (id, false)],
        "the frames in between neither open nor close a scope, and the end closes it"
    );
}

/// A retarget continues the same timeline, so it must not open a second
/// suppression scope — and the one open scope still closes at the end.
#[test]
fn a_retarget_does_not_open_a_second_suppression_scope() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(400.0, 300.0, 600.0, 450.0);
    let second = rect(200.0, 100.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().window_server_frames.insert(id, from);

    host.register_frame_animations(
        &animated_report(id, from, first),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    host.register_frame_animations(
        &animated_report(id, first, second),
        space,
        false,
        &BTreeSet::new(),
        now + Duration::from_millis(40),
    );
    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true)],
        "a retarget keeps the timeline, so it keeps the one open scope"
    );

    for step in 0..=60 {
        host.advance_frame_animations(now + Duration::from_millis(40 + step * 10));
    }
    assert!(
        !host.frame_animator.owns(id),
        "the retargeted timeline ended"
    );
    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true), (id, false)],
        "exactly one scope was opened and it was closed"
    );
}

/// An interruption class that drops the timeline must close its suppression
/// scope: an abandoned animation may not leave the application's own
/// animation turned off.
#[test]
fn an_interrupted_frame_timeline_closes_its_suppression_scope() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    host.cancel_frame_animations("layout writes are gated");

    assert!(!host.frame_animator.owns(id), "the interruption dropped it");
    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true), (id, false)],
        "the interruption closes the scope it opened"
    );
}

/// A quit inside an animation must hand the application's own animation back:
/// the shutdown path releases every open timeline before the process leaves.
#[test]
fn a_shutdown_inside_an_animation_releases_the_suppression_scope() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    assert_eq!(timeline_scopes(&world), vec![(id, true)]);

    host.shutdown();

    assert_eq!(
        timeline_scopes(&world),
        vec![(id, true), (id, false)],
        "shutdown closes the scope it opened, and reports nothing about it"
    );
}
