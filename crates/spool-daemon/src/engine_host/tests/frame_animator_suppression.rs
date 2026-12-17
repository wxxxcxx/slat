//! The Frame Animation timeline never suppresses `AXEnhancedUserInterface`
//! (Item #196 ticket 01).
//!
//! Only `WriteKind::Park` and `WriteKind::Unpark` suppress the application's
//! own animation for their single write. An animated timeline interpolates
//! ordinary `Place` frames and never opens or closes a timeline-scoped hold,
//! whether it completes, retargets, is interrupted or the daemon shuts down.

use super::frame_animator::{animated_host, animated_report, rect};
use super::*;
use std::time::{Duration, Instant};

/// Every park/unpark write the engine issued, in order: `(window, kind)`.
/// Only these two kinds may suppress `AXEnhancedUserInterface`; an animated
/// timeline emits ordinary placement frames instead and must record none.
fn park_unpark_writes(world: &Rc<RefCell<TestWorld>>) -> Vec<(WindowId, String)> {
    world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter_map(|event| {
            let (label, id) = event.split_once(':')?;
            if label != "park" && label != "unpark" {
                return None;
            }
            let id = WindowId(id.parse().ok()?);
            Some((id, label.to_string()))
        })
        .collect()
}

fn animated_writes(world: &Rc<RefCell<TestWorld>>) -> Vec<WindowId> {
    world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter_map(|event| {
            let (label, id) = event.split_once(':')?;
            if label != "animated-write" {
                return None;
            }
            Some(WindowId(id.parse().ok()?))
        })
        .collect()
}

/// Historical name kept for test identity; a frame timeline never opens a suppression scope: the animated frames are
/// ordinary placements, and the timeline ends without toggling EUI.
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
    assert!(
        park_unpark_writes(&world).is_empty(),
        "starting a timeline must not emit a park/unpark suppression write"
    );

    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id), "the timeline ended");
    assert!(
        !animated_writes(&world).is_empty(),
        "the timeline wrote animated placement frames"
    );
    assert!(
        park_unpark_writes(&world).is_empty(),
        "the frames and the end issue no park/unpark suppression write"
    );
}

/// Historical name kept for test identity; a retarget keeps the same timeline and still never opens a suppression
/// scope.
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
    assert!(
        park_unpark_writes(&world).is_empty(),
        "a retarget keeps the timeline and issues no park/unpark write"
    );

    for step in 0..=60 {
        host.advance_frame_animations(now + Duration::from_millis(40 + step * 10));
    }
    assert!(
        !host.frame_animator.owns(id),
        "the retargeted timeline ended"
    );
    assert!(park_unpark_writes(&world).is_empty());
}

/// Historical name kept for test identity; an interruption drops the timeline without touching EUI: no timeline hold
/// exists that would need closing.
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
    assert!(
        park_unpark_writes(&world).is_empty(),
        "the interruption issues no park/unpark suppression write"
    );
}

/// Historical name kept for test identity; a quit inside an animation has no timeline-level EUI scope to release.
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
    assert!(park_unpark_writes(&world).is_empty());

    host.shutdown();

    assert!(
        park_unpark_writes(&world).is_empty(),
        "shutdown issues no park/unpark suppression write"
    );
}
