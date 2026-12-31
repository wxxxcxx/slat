//! Item #196 ticket 03: the stand-in frame timeline never suppresses
//! `AXEnhancedUserInterface`. Only `WriteKind::Park` and `WriteKind::Unpark`
//! suppress the application's own animation; the stand-in timeline writes no
//! real window at all.

use super::frame_animator::{animated_host, rect};
use super::*;
use slat_platform_api::legacy::LogicalWindowId;
use std::time::{Duration, Instant};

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
            Some((WindowId(id.parse().ok()?), label.to_string()))
        })
        .collect()
}

fn start(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>, now: Instant) {
    host.start_stand_in_frame_animation(
        LogicalWindowId(1),
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
}

#[test]
fn a_frame_timeline_opens_one_suppression_scope_and_closes_it_at_its_end() {
    let (mut host, world) = animated_host();
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    start(&mut host, now);
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(host.active_stand_in_flight_windows().is_empty());
    assert!(
        park_unpark_writes(&world).is_empty(),
        "the timeline never touches EUI"
    );
    assert!(
        world.borrow().write_axes.is_empty(),
        "no real-window writes"
    );
}

#[test]
fn a_retarget_does_not_open_a_second_suppression_scope() {
    let (mut host, world) = animated_host();
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    start(&mut host, now);
    host.start_stand_in_frame_animation(
        LogicalWindowId(1),
        rect(100.0, 0.0, 100.0, 100.0),
        rect(600.0, 0.0, 100.0, 100.0),
        now + Duration::from_millis(40),
    );
    for step in 0..=60 {
        host.advance_frame_animations(now + Duration::from_millis(40 + step * 10));
    }
    assert!(host.active_stand_in_flight_windows().is_empty());
    assert!(park_unpark_writes(&world).is_empty());
}

#[test]
fn an_interrupted_frame_timeline_closes_its_suppression_scope() {
    let (mut host, world) = animated_host();
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    start(&mut host, now);
    host.cancel_frame_animations("layout writes are gated");
    assert!(host.active_stand_in_flight_windows().is_empty());
    assert!(park_unpark_writes(&world).is_empty());
}

#[test]
fn a_shutdown_inside_an_animation_releases_the_suppression_scope() {
    let (mut host, world) = animated_host();
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    start(&mut host, now);
    host.shutdown();
    assert!(park_unpark_writes(&world).is_empty());
}
