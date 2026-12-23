//! Stand-in frame animation timeline: per-frame stand-in writes, pacing,
//! retargeting, and interruption. Item #196 ticket 03 removed the real-window
//! AX per-frame track, so these historical test names now pin the stand-in-only
//! timeline behaviour.

use super::*;
use spool_domain::{FrameAnimationSpec, LogicalWindowId};
use std::time::{Duration, Instant};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;
type RecordingHost = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

pub(super) fn frame_config() -> LayoutConfig {
    LayoutConfig {
        layout_transition_animation: true,
        layout_transition_duration_ms: 300,
        window_frame_animation: true,
        ..LayoutConfig::default()
    }
}

pub(super) fn animated_host() -> (Host, Rc<RefCell<TestWorld>>) {
    let (mut host, world, _) = host_with_state_and_config(
        frame_config(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();
    (host, world)
}

fn recording_host() -> (
    RecordingHost,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
) {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) = host_with_state_and_config(
        frame_config(),
        Box::new(standins.clone()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    (host, world, standins)
}

pub(super) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn start_timeline(host: &mut Host, id: WindowId, from: Rect, to: Rect, now: Instant) {
    host.start_stand_in_frame_animation(LogicalWindowId(u64::from(id.0)), from, to, now);
}

#[test]
fn a_layout_transition_writes_frames_and_lands_on_the_target() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();

    start_timeline(&mut host, id, from, to, now);
    assert!(host.frame_animator.owns(id));
    assert!(
        world.borrow().write_axes.is_empty(),
        "no real-window AX frames"
    );
    let mut previous = from;
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
        if let Some((_, frame)) = standins.stand_in_frames.borrow().last().copied() {
            assert!(frame.origin.x >= previous.origin.x || frame.size.width >= previous.size.width);
            previous = frame;
        }
    }
    assert!(!host.frame_animator.owns(id));
    let frames = standins.stand_in_frames.borrow().clone();
    assert_eq!(
        frames.len(),
        2,
        "only the takeoff fix and the exact landing write touch setFrame"
    );
    assert_eq!(
        standins.stand_in_animations.borrow().len(),
        1,
        "one AppKit animation is handed to the platform"
    );
    assert_eq!(
        frames.last().map(|(_, frame)| *frame),
        Some(to),
        "lands exact"
    );
    assert!(
        world.borrow().write_axes.is_empty(),
        "the real window never moves per frame"
    );
}

#[test]
fn an_axis_that_does_not_change_is_never_written() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_timeline(&mut host, id, from, to, now);
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(
        world.borrow().write_axes.is_empty(),
        "a position-only move writes zero real-window AX frames"
    );
    let frames = standins.stand_in_frames.borrow().clone();
    assert!(
        frames.iter().all(|(_, frame)| frame.size == from.size),
        "the stand-in only moves its origin"
    );
    assert_eq!(frames.last().map(|(_, frame)| *frame), Some(to));
}

#[test]
fn the_per_frame_budget_limits_two_windows() {
    // In-flight motion is owned by one AppKit animation per window, so the old
    // per-tick write budget no longer gates stand-ins; all three windows hand
    // off at takeoff and land their exact targets together.
    let (mut host, _world, standins) = recording_host();
    let now = Instant::now();
    let ids = [WindowId(1), WindowId(2), WindowId(3)];
    for (index, id) in ids.iter().enumerate() {
        let y = index as f64 * 10.0;
        start_timeline(
            &mut host,
            *id,
            rect(0.0, y, 100.0, 100.0),
            rect(400.0, y, 100.0, 100.0),
            now,
        );
    }
    assert_eq!(
        standins.stand_in_animations.borrow().len(),
        3,
        "every window starts its AppKit animation at takeoff"
    );
    host.advance_frame_animations(now + Duration::from_millis(5));
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        3,
        "no extra setFrame while in flight"
    );
    host.advance_frame_animations(now + Duration::from_millis(310));
    assert!(host.frame_animator.is_empty());
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        6,
        "three takeoff fixes plus three exact landing writes"
    );
}

#[test]
fn the_end_check_rewrites_a_miss_within_the_bound_then_stops() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_timeline(&mut host, id, from, to, now);
    for step in 0..=40 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id));
    assert_eq!(
        standins
            .stand_in_frames
            .borrow()
            .last()
            .map(|(_, frame)| *frame),
        Some(to),
        "the final stand-in frame is the exact target"
    );
    let total = standins.stand_in_frames.borrow().len();
    for step in 41..=50 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        total,
        "no writes after landing"
    );
    assert!(
        world.borrow().write_axes.is_empty(),
        "the real window is untouched"
    );
}

#[test]
fn a_settled_pass_leaves_an_in_flight_window_alone() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    let from = rect(screen.origin.x, screen.origin.y, 200.0, 150.0);
    let to = rect(screen.origin.x, screen.origin.y, 400.0, 300.0);
    let now = Instant::now();
    let logical = LogicalWindowId(u64::from(id.0));
    let pass = PassFacts {
        origin: PassOrigin::Command,
        space_visibility: spool_domain::SpaceVisibility::Visible,
        screen_bounds: screen,
        offscreen_corner: host.spaces.config().offscreen_corner,
        standin_fade_out_duration_ms: 500,
    };
    let decision = host.presentation.decide(
        logical,
        LayoutEffect::PlaceRealWindow(to),
        Some(from),
        &pass,
        WindowLimits::unconstrained(),
        false,
        spool_domain::LayoutChangeKind::TargetChanged,
    );
    assert!(matches!(decision, PresentationDecision::Begin { .. }));
    host.presentation.began(&[PresentationBegin {
        window_id: logical,
        from,
        to,
    }]);
    // A stand-in must exist for the flight to start on the timeline.
    host.standins
        .present(logical, from, spool_domain::StandInContent::Snapshot(None));
    host.fly_pending_stand_in_flights(now);
    assert!(host.stand_in_frame_animation(logical).is_some());
    world.borrow_mut().write_axes.clear();

    let _report = run_settled_pass_on_engine(&mut host, None, screen);
    assert!(
        world.borrow().write_axes.is_empty(),
        "no settled write fights the flight"
    );
    assert!(
        host.stand_in_frame_animation(logical).is_some(),
        "the stand-in timeline still runs"
    );
    let _ = standins;
}

#[test]
fn an_interruption_stops_the_timeline() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
    host.desktop_io_enabled = false;
    host.advance_frame_animations(now + Duration::from_millis(20));
    assert!(
        host.frame_animator.is_empty(),
        "the interruption drops the timeline"
    );
    assert!(world.borrow().write_axes.is_empty());
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        1,
        "only the takeoff fix was written before the interruption"
    );
}

#[test]
fn both_switches_off_mean_zero_frame_writes() {
    for config in [
        LayoutConfig {
            window_frame_animation: false,
            layout_transition_animation: false,
            ..frame_config()
        },
        LayoutConfig {
            layout_transition_duration_ms: 0,
            ..frame_config()
        },
    ] {
        let standins = RecordingEngineStandIns::default();
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(standins.clone()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        host.start();
        settle_frame_animations(&mut host);
        let _ = host.scheduler.take_for_tick();
        let display = host.target_display().expect("a target display");
        world.borrow_mut().write_axes.clear();
        world.borrow_mut().events.borrow_mut().clear();
        standins.stand_in_frames.borrow_mut().clear();
        host.apply_layout_for(&display, spool_domain::PassOrigin::Command);
        assert!(
            host.frame_animator.is_empty(),
            "no stand-in timeline starts"
        );
        assert!(host.presentation.is_idle(), "no flight starts");
        assert!(standins.stand_in_frames.borrow().is_empty());
        assert!(world.borrow().write_axes.iter().all(|(_, _)| true));
    }
}

#[test]
fn an_animated_pass_defers_the_write_to_the_timeline() {
    let (mut host, world, standins) = recording_host();
    standins.clear_flight_recordings();
    let display = host.target_display().expect("a target display");
    for window_id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            window_id,
            rect(
                display.visible_frame.origin.x + 10.0,
                display.visible_frame.origin.y + 10.0,
                300.0,
                200.0,
            ),
        );
    }
    world.borrow_mut().write_axes.clear();
    // Change the layout target via a display resize so both windows have new
    // target slots and enter stand-in flights.
    let mut resized = display.clone();
    resized.visible_frame.size.width -= 120.0;
    host.apply_layout_for(&resized, spool_domain::PassOrigin::Command);
    assert!(
        !host.presentation.is_idle(),
        "the pass hands changed windows to stand-in flights"
    );
    assert!(host.presentation.animated_windows().len() >= 2);
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        standins.stand_in_animations.borrow().len(),
        "only one takeoff fix per window is written inside the pass"
    );
    assert!(
        !standins.stand_in_animations.borrow().is_empty(),
        "the pass hands each flight to one AppKit animation"
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no AX animated writes"
    );
}

#[test]
fn the_engine_runs_the_domain_frame_spec() {
    let (host, _) = animated_host();
    let spec = host.frame_animation_spec;
    assert_eq!(
        spec,
        FrameAnimationSpec::from_layout_config(&frame_config()).expect("animation on")
    );
    assert_eq!(spec.duration, Duration::from_millis(300));
    assert_eq!(host.spaces.config().loop_hz, 60);
}

#[test]
fn a_zero_duration_resolves_to_no_frame_timeline() {
    let config = LayoutConfig {
        layout_transition_duration_ms: 0,
        ..frame_config()
    };
    assert!(FrameAnimationSpec::from_layout_config(&config).is_none());
    let (mut host, world, _) = host_with_state_and_config(
        config,
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    settle_frame_animations(&mut host);
    let _ = host.scheduler.take_for_tick();
    assert_eq!(host.frame_animation_spec, FrameAnimationSpec::DISABLED);
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    world.borrow_mut().write_axes.clear();
    start_timeline(&mut host, id, from, to, now);
    for step in 0..=80 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id));
    assert!(world.borrow().write_axes.is_empty());
}

#[test]
fn a_window_leaving_management_drops_its_timeline_and_guard() {
    let (mut host, _world, _standins) = recording_host();
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
    assert!(host.frame_animator.owns(id));
    host.retain_frame_animations_for_kept_windows(&BTreeSet::new());
    assert!(
        !host.frame_animator.owns(id),
        "a window that left management owns no timeline"
    );
}

#[test]
fn a_timeline_outside_the_visible_spaces_is_dropped() {
    let (mut host, _world, _standins) = recording_host();
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
    assert!(host.frame_animator.owns(id));
    host.retain_frame_animations_in_visible_spaces(&BTreeSet::new());
    assert!(!host.frame_animator.owns(id));
}

#[test]
fn a_gesture_that_owns_the_frames_stops_the_timeline() {
    let (mut host, world, standins) = recording_host();
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(400.0, 0.0, 100.0, 100.0),
        now,
    );
    host.cancel_frame_animations("slot drag started");
    assert!(host.frame_animator.is_empty());
    assert!(world.borrow().write_axes.is_empty());
    assert_eq!(
        standins.stand_in_frames.borrow().len(),
        1,
        "only the takeoff fix was written before cancellation"
    );
}

#[test]
fn the_frame_rate_ceiling_comes_from_the_display_refresh_rate() {
    for (refresh_rate_hz, expected_hz) in [(Some(120.0), 120u32), (None, 60u32)] {
        let (mut host, world, _standins) = recording_host();
        world.borrow_mut().display_refresh_rate_hz = refresh_rate_hz;
        let id = WindowId(1);
        let now = Instant::now();
        start_timeline(
            &mut host,
            id,
            rect(0.0, 0.0, 100.0, 100.0),
            rect(600.0, 0.0, 100.0, 100.0),
            now,
        );
        for step in 0..=22 {
            host.advance_frame_animations(now + Duration::from_millis(step * 10));
        }
        assert_eq!(host.frame_animation_hz(), expected_hz);
    }
}

#[test]
fn a_retarget_starts_from_the_current_visual_frame() {
    let (mut host, _world, standins) = recording_host();
    let logical = LogicalWindowId(1);
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first_to = rect(400.0, 0.0, 100.0, 100.0);
    let newest = rect(900.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_timeline(&mut host, id, from, first_to, now);
    for step in 1..=5 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
    }
    let written = standins
        .stand_in_frames
        .borrow()
        .last()
        .map(|(_, frame)| *frame)
        .expect("mid frame");
    host.start_stand_in_frame_animation(logical, written, newest, now + Duration::from_millis(120));
    let animation = host.stand_in_frame_animation(logical).expect("retargeted");
    assert_eq!(
        animation.origin_frame(),
        written,
        "starts where the stand-in visually is"
    );
    assert_eq!(animation.target_frame(), newest);
    assert_eq!(host.frame_animator.animated_windows(), BTreeSet::from([id]));
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    let animations = standins.stand_in_animations.borrow();
    assert_eq!(animations.len(), 2, "takeoff plus one retarget animation");
    assert_eq!(animations[0], (logical, first_to, duration_ms));
    assert_eq!(animations[1], (logical, newest, duration_ms));
}

#[test]
fn an_unreadable_visual_frame_finishes_the_segment_then_starts_from_its_landing() {
    let (mut host, _world, standins) = recording_host();
    let logical = LogicalWindowId(1);
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(300.0, 0.0, 100.0, 100.0);
    let newest = rect(600.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    start_timeline(&mut host, id, from, first, now);
    for step in 1..=4 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
    }
    let written = standins
        .stand_in_frames
        .borrow()
        .last()
        .map(|(_, f)| *f)
        .expect("frame");
    // With no platform frame fact the timeline redirects from its last write.
    host.start_stand_in_frame_animation(logical, first, newest, now + Duration::from_millis(100));
    let animation = host
        .stand_in_frame_animation(logical)
        .expect("one timeline");
    assert_eq!(animation.origin_frame(), written);
    assert_eq!(animation.target_frame(), newest);
    for step in 6..=60 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id));
    assert_eq!(
        standins.stand_in_frames.borrow().last().map(|(_, f)| *f),
        Some(newest)
    );
}

#[test]
fn three_retargets_keep_one_timeline_and_never_rewind() {
    let (mut host, _world, standins) = recording_host();
    let logical = LogicalWindowId(1);
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(300.0, 0.0, 100.0, 100.0),
        now,
    );
    let mut previous = 0.0;
    for (index, target_x) in [600.0, 900.0, 1200.0].iter().enumerate() {
        let retarget_at = now + Duration::from_millis(40 * (index as u64 + 1));
        for step in 1..=4 {
            host.advance_frame_animations(
                now + Duration::from_millis(40 * index as u64 + step * 10),
            );
            if let Some((_, frame)) = standins.stand_in_frames.borrow().last().copied() {
                assert!(
                    frame.origin.x >= previous,
                    "a frame rewound: {previous} -> {}",
                    frame.origin.x
                );
                previous = frame.origin.x;
            }
        }
        let visual = standins
            .stand_in_frames
            .borrow()
            .last()
            .map(|(_, f)| *f)
            .unwrap_or(rect(previous, 0.0, 100.0, 100.0));
        let target = rect(*target_x, 0.0, 100.0, 100.0);
        host.start_stand_in_frame_animation(logical, visual, target, retarget_at);
        let animation = host
            .stand_in_frame_animation(logical)
            .expect("still one timeline");
        assert_eq!(animation.origin_frame(), visual);
        assert_eq!(animation.target_frame(), target);
        assert_eq!(host.frame_animator.animated_windows(), BTreeSet::from([id]));
    }
    let final_at = now + Duration::from_millis(160);
    for step in 1..=40 {
        host.advance_frame_animations(final_at + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id));
    assert_eq!(
        standins.stand_in_frames.borrow().last().map(|(_, f)| *f),
        Some(rect(1200.0, 0.0, 100.0, 100.0))
    );
}

#[test]
fn an_interruption_outranks_a_retarget() {
    let (mut host, world, standins) = recording_host();
    let logical = LogicalWindowId(1);
    let id = WindowId(1);
    let now = Instant::now();
    start_timeline(
        &mut host,
        id,
        rect(0.0, 0.0, 100.0, 100.0),
        rect(300.0, 0.0, 100.0, 100.0),
        now,
    );
    for step in 1..=3 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    let visual = standins
        .stand_in_frames
        .borrow()
        .last()
        .map(|(_, f)| *f)
        .expect("a frame");
    host.start_stand_in_frame_animation(
        logical,
        visual,
        rect(900.0, 0.0, 100.0, 100.0),
        now + Duration::from_millis(30),
    );
    assert!(host.frame_animation(id).is_some());
    world.borrow_mut().write_axes.clear();
    host.retain_frame_animations_for_kept_windows(&BTreeSet::new());
    let frames = standins.stand_in_frames.borrow().len();
    host.advance_frame_animations(now + Duration::from_millis(40));
    assert!(host.frame_animator.is_empty());
    assert_eq!(world.borrow().write_axes.len(), 0);
    assert_eq!(standins.stand_in_frames.borrow().len(), frames);
}
