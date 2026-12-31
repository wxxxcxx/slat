//! Stand-in frame timeline: the single motion track after Item #196 ticket 03.
//! Real windows take no per-frame AX writes; only Slat-owned stand-ins move
//! on the engine clock.

use super::*;
use slat_platform_api::legacy::LogicalWindowId;
use std::time::{Duration, Instant};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

fn timeline_host() -> (Host, Rc<RefCell<TestWorld>>, RecordingEngineStandIns) {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) = host_with_state_and_config(
        frame_animator::frame_config(),
        standins.clone().into(),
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
    assert_eq!(first.target, second.target);
    assert_eq!(
        standins.stand_in_animations.borrow().len(),
        2,
        "both stand-ins hand off one animation at takeoff"
    );

    let takeoff_frames = standins.stand_in_frames.borrow().len();
    for step in 1..=8 {
        let real_before = world.borrow().write_axes.len();
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let real_ops = real_operations_since(&world, real_before);
        let stand_frames = standins.stand_in_frames.borrow().len() - stand_before;
        assert_eq!(real_ops, 0, "the real window gets no per-frame write");
        assert_eq!(
            stand_frames, 2,
            "each tick writes one interpolated frame per stand-in"
        );
    }
    assert!(
        standins.stand_in_frames.borrow().len() > takeoff_frames,
        "the stand-ins moved on the engine clock"
    );
}

#[test]
fn the_seam_ends_on_the_same_frame_in_the_same_tick() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (from, to) = move_segment(100.0);
    host.start_stand_in_frame_animation(LogicalWindowId(1), from, to, now);
    host.start_stand_in_frame_animation(LogicalWindowId(2), from, to, now);
    let takeoff_frames = standins.stand_in_frames.borrow().len();

    let mut end_ticks = [None; 2];
    for step in 1..=80u64 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        for (index, id) in [LogicalWindowId(1), LogicalWindowId(2)]
            .into_iter()
            .enumerate()
        {
            if end_ticks[index].is_none() && host.stand_in_frame_animation(id).is_none() {
                end_ticks[index] = Some(step);
            }
        }
        if end_ticks.iter().all(Option::is_some) {
            break;
        }
    }
    assert_eq!(
        end_ticks[0], end_ticks[1],
        "both timelines end in the same tick"
    );
    assert!(
        end_ticks[0].is_some(),
        "both timelines reach their deadline"
    );
    assert!(
        standins.stand_in_frames.borrow().len() > takeoff_frames + 2,
        "the engine writes interpolated frames before the exact landing"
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
    assert_eq!(
        standins.stand_in_animations.borrow().len(),
        3,
        "each stand-in starts one AppKit animation"
    );
    let takeoff_frames = standins.stand_in_frames.borrow().len();
    for step in 1..=8u64 {
        let before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        assert_eq!(
            standins.stand_in_frames.borrow().len() - before,
            3,
            "tick {step}: each of the three stand-ins writes one frame"
        );
    }
    host.advance_frame_animations(now + Duration::from_millis(310));
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        takeoff_frames + 8 * 3 + 3,
        "all three land exact targets on the expiry tick"
    );
    assert!(
        world.borrow().write_axes.is_empty(),
        "real windows are untouched"
    );
}

#[test]
fn takeoff_writes_the_origin_and_hands_one_animation_to_the_target() {
    let (mut host, _world, standins) = timeline_host();
    let now = Instant::now();
    let logical = LogicalWindowId(1);
    let (from, to) = move_segment(100.0);
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    host.start_stand_in_frame_animation(logical, from, to, now);
    assert_eq!(
        *standins.stand_in_frames.borrow(),
        vec![(logical, from)],
        "takeoff pins the stand-in exactly on its origin"
    );
    assert_eq!(
        *standins.stand_in_animations.borrow(),
        vec![(logical, to, duration_ms)],
        "one animation hands the exact target and duration to the platform"
    );
}

#[test]
fn in_flight_ticks_write_no_frames_and_the_deadline_lands_exact_once() {
    let (mut host, _world, standins) = timeline_host();
    let now = Instant::now();
    let logical = LogicalWindowId(1);
    let (from, to) = move_segment(100.0);
    host.start_stand_in_frame_animation(logical, from, to, now);
    let mut previous = from;
    for step in 1..=6 {
        let before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 25));
        let frames = standins.stand_in_frames.borrow();
        assert_eq!(
            frames.len(),
            before + 1,
            "tick {step}: in-flight geometry writes one interpolated frame"
        );
        let frame = frames.last().expect("moving frame").1;
        assert_eq!(frame.size, from.size, "the stand-in only moves its origin");
        assert!(
            frame.origin.x >= previous.origin.x && frame.origin.x < to.origin.x,
            "tick {step}: frame moves toward the target"
        );
        previous = frame;
        assert!(host.stand_in_frame_animation(logical).is_some());
    }
    host.advance_frame_animations(now + Duration::from_millis(300));
    assert!(host.stand_in_frame_animation(logical).is_none());
    assert_eq!(
        standins
            .stand_in_frames
            .borrow()
            .last()
            .map(|(_, frame)| *frame),
        Some(to),
        "the deadline writes the exact target once"
    );
    assert_eq!(
        standins.stand_in_animations.borrow().len(),
        1,
        "landing starts no second flight handoff"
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
        standins.clone().into(),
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
        space_visibility: slat_platform_api::legacy::SpaceVisibility::Visible,
        screen_bounds: display.visible_frame,
        offscreen_corner: host.spaces.config().offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let decision = host.presentation.decide(
        LogicalWindowId(1),
        LayoutEffect::PlaceRealWindow(to),
        Some(from),
        &pass,
        WindowLimits::unconstrained(),
        false,
        slat_platform_api::legacy::LayoutChangeKind::TargetChanged,
    );
    assert_eq!(decision, PresentationDecision::Write);
    assert!(host.stand_in_frame_animation(LogicalWindowId(1)).is_none());
    host.advance_frame_animations(Instant::now() + Duration::from_millis(500));
    assert!(standins.stand_in_frames.borrow().is_empty());
}
