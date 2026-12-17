//! Stand-in frame timeline: the single motion track after Item #196 ticket 03.
//! Real windows take no per-frame AX writes; only Spool-owned stand-ins move
//! on the engine clock.

use super::*;
use spool_domain::FrameAnimationSpec;
use spool_domain::LogicalWindowId;
use std::time::{Duration, Instant};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

const BUDGET: usize = FrameAnimationSpec::LAYOUT_TRANSITION.max_writes_per_frame;

fn timeline_host() -> (Host, Rc<RefCell<TestWorld>>, RecordingEngineStandIns) {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) = host_with_state_and_config(
        frame_animator::frame_config(),
        Box::new(standins.clone()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    (host, world, standins)
}

fn move_segment(x: f64) -> (Rect, Rect) {
    (
        frame_animator::rect(x, 100.0, 300.0, 200.0),
        frame_animator::rect(x + 240.0, 100.0, 300.0, 200.0),
    )
}

fn real_operations_since(world: &Rc<RefCell<TestWorld>>, from: usize) -> usize {
    world.borrow().write_axes[from..].len()
}

#[test]
fn a_real_window_and_a_stand_in_write_on_the_same_tick() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (from, to) = move_segment(100.0);
    host.start_stand_in_frame_animation(LogicalWindowId(1), from, to, now);
    host.start_stand_in_frame_animation(LogicalWindowId(2), from, to, now);
    let first = host
        .stand_in_frame_animation(LogicalWindowId(1))
        .expect("timeline");
    let second = host
        .stand_in_frame_animation(LogicalWindowId(2))
        .expect("timeline");
    assert_eq!(first.target_frame(), second.target_frame());

    let mut paired_ticks = 0;
    for step in 1..=8 {
        let real_before = world.borrow().write_axes.len();
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let real_ops = real_operations_since(&world, real_before);
        let stand_frames = standins.stand_in_frames.borrow().len() - stand_before;
        assert_eq!(real_ops, 0, "the real window gets no per-frame write");
        assert!(
            stand_frames <= BUDGET,
            "stand-in writes stay inside the budget"
        );
        if stand_frames > 0 {
            paired_ticks += 1;
        }
    }
    assert!(
        paired_ticks >= 6,
        "stand-ins wrote on many ticks: {paired_ticks}"
    );
}

#[test]
fn the_seam_ends_on_the_same_frame_in_the_same_tick() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (from, to) = move_segment(100.0);
    host.start_stand_in_frame_animation(LogicalWindowId(1), from, to, now);
    host.start_stand_in_frame_animation(LogicalWindowId(2), from, to, now);

    let mut moving_ticks = 0;
    for step in 1..=80u64 {
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let this_tick = standins.stand_in_frames.borrow().len() - stand_before;
        if this_tick > 0 {
            moving_ticks += 1;
        }
        if host.stand_in_frame_animation(LogicalWindowId(1)).is_none()
            && host.stand_in_frame_animation(LogicalWindowId(2)).is_none()
        {
            break;
        }
    }
    assert!(
        moving_ticks >= 8,
        "the seam moves over many ticks: {moving_ticks}"
    );
    assert!(
        host.stand_in_frame_animation(LogicalWindowId(1)).is_none()
            && host.stand_in_frame_animation(LogicalWindowId(2)).is_none(),
        "both timelines end together"
    );
    let frames = standins.stand_in_frames.borrow().clone();
    for id in [LogicalWindowId(1), LogicalWindowId(2)] {
        let last = frames
            .iter()
            .rev()
            .find(|(window, _)| *window == id)
            .map(|(_, rect)| *rect);
        assert_eq!(last, Some(to), "each stand-in lands the exact target");
    }
    assert!(
        world.borrow().write_axes.is_empty(),
        "no real-window AX frames were ever written"
    );
}

#[test]
fn a_gesture_stops_both_sides_without_moving_either() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (from, to) = move_segment(100.0);
    host.start_stand_in_frame_animation(LogicalWindowId(1), from, to, now);
    for step in 1..=3 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
    }
    let frames_before = standins.stand_in_frames.borrow().len();
    let stand_last = standins
        .stand_in_frames
        .borrow()
        .last()
        .map(|(_, rect)| *rect);
    assert!(frames_before > 0, "precondition: the stand-in moved");

    host.settle_frame_animations_for_gesture("a gesture owns the frames");
    assert!(host.stand_in_frame_animation(LogicalWindowId(1)).is_none());
    assert_eq!(standins.stand_in_frames.borrow().len(), frames_before);
    assert_eq!(
        standins
            .stand_in_frames
            .borrow()
            .last()
            .map(|(_, rect)| *rect),
        stand_last
    );
    for step in 4..=6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
    }
    assert_eq!(standins.stand_in_frames.borrow().len(), frames_before);
    assert!(world.borrow().write_axes.is_empty());
}

#[test]
fn each_write_path_holds_its_own_frame_budget() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    for index in 0..3 {
        let (from, to) = move_segment(100.0 + f64::from(index) * 40.0);
        host.start_stand_in_frame_animation(LogicalWindowId(index as u64 + 1), from, to, now);
    }
    let mut total_frames = 0usize;
    for step in 1..=8u64 {
        let before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let this_tick = standins.stand_in_frames.borrow().len() - before;
        assert!(
            this_tick <= BUDGET,
            "tick {step}: {this_tick} over the budget"
        );
        total_frames += this_tick;
    }
    assert!(total_frames >= 8, "stand-ins keep moving");
    assert!(
        world.borrow().write_axes.is_empty(),
        "real windows are untouched"
    );
}

#[test]
fn animation_off_starts_no_stand_in_timeline() {
    let standins = RecordingEngineStandIns::default();
    let config = LayoutConfig {
        layout_transition_animation: false,
        window_frame_animation: false,
        ..frame_animator::frame_config()
    };
    let (mut host, world, _) = host_with_state_and_config(
        config,
        Box::new(standins.clone()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    let (from, to) = move_segment(100.0);
    world.borrow_mut().frames.insert(WindowId(1), from);
    let display = host.target_display().expect("display");
    let pass = PassFacts {
        origin: PassOrigin::Command,
        screen_bounds: display.visible_frame,
        offscreen_corner: host.spaces.config().offscreen_corner,
    };
    let decision = host.presentation.decide(
        LogicalWindowId(1),
        LayoutEffect::PlaceRealWindow(to),
        Some(from),
        &pass,
        WindowLimits::unconstrained(),
        false,
    );
    assert_eq!(decision, PresentationDecision::Write);
    assert!(host.stand_in_frame_animation(LogicalWindowId(1)).is_none());
    host.advance_frame_animations(Instant::now() + Duration::from_millis(500));
    assert!(standins.stand_in_frames.borrow().is_empty());
}
