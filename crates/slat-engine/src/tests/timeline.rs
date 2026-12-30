//! Fake-time tests for the engine-owned stand-in flight timeline: takeoff,
//! eased frame sequence, retarget, interrupt/resume, opacity math and exact
//! endpoint landing. No clock is read inside the timeline.

use crate::{FrameTimeline, FrameTimelineSpec, OpacityFade, TimelineFrame};
use slat_core::Rect;
use slat_platform_api::PlatformWindow;
use std::time::{Duration, Instant};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn win(id: u64) -> PlatformWindow {
    PlatformWindow::from_raw_parts(id, 1)
}

fn spec(duration_ms: u64) -> FrameTimelineSpec {
    FrameTimelineSpec {
        duration: Duration::from_millis(duration_ms),
    }
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{label}: {actual} != {expected}"
    );
}

fn moving_frame(steps: &[TimelineFrame]) -> Rect {
    match steps {
        [TimelineFrame::Moving { frame, .. }] => *frame,
        other => panic!("expected one Moving step, got {other:?}"),
    }
}

fn moving_opacity(steps: &[TimelineFrame]) -> Option<f64> {
    match steps {
        [TimelineFrame::Moving { opacity, .. }] => *opacity,
        other => panic!("expected one Moving step, got {other:?}"),
    }
}

fn arrived(steps: &[TimelineFrame]) -> (Rect, Option<f64>) {
    match steps {
        [TimelineFrame::Arrived { frame, opacity, .. }] => (*frame, *opacity),
        other => panic!("expected one Arrived step, got {other:?}"),
    }
}

#[test]
fn timeline_takeoff_advances_the_eased_frame_sequence_and_lands_exact() {
    let t0 = Instant::now();
    let handle = win(10);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin(handle, from, target, t0);

    assert_eq!(
        timeline.next_deadline(),
        Some(t0 + Duration::from_millis(100))
    );
    assert_eq!(moving_frame(&timeline.advance(t0)), from);

    // The cubic bezier (0.33, 1.0, 0.68, 1.0) is heavily front-loaded: these
    // expected positions come from evaluating the curve independently at
    // progress 0.2, 0.4, 0.5 and 0.8.
    let at_20 = moving_frame(&timeline.advance(t0 + Duration::from_millis(20)));
    assert_close(at_20.origin.x, 400.0 * 0.488, "20ms");
    let at_40 = moving_frame(&timeline.advance(t0 + Duration::from_millis(40)));
    assert_close(at_40.origin.x, 400.0 * 0.7814336893307299, "40ms");
    let at_50 = moving_frame(&timeline.advance(t0 + Duration::from_millis(50)));
    assert_close(at_50.origin.x, 400.0 * 0.8722017480412668, "50ms");
    let at_80 = moving_frame(&timeline.advance(t0 + Duration::from_millis(80)));
    assert_close(at_80.origin.x, 400.0 * 0.9914041416831615, "80ms");
    let at_99 = moving_frame(&timeline.advance(t0 + Duration::from_millis(99)));
    assert!(at_99.origin.x > at_80.origin.x);
    assert!(at_99.origin.x < target.origin.x);

    let (landed, opacity) = arrived(&timeline.advance(t0 + Duration::from_millis(100)));
    assert_eq!(landed, target, "duration expiry lands the exact target");
    assert_eq!(opacity, None);
    assert!(timeline.is_empty());
    assert_eq!(timeline.next_deadline(), None);
    assert!(timeline.advance(t0 + Duration::from_millis(120)).is_empty());
}

#[test]
fn timeline_overshoot_clamps_to_the_exact_target_frame() {
    let t0 = Instant::now();
    let handle = win(11);
    let from = rect(10.0, 20.0, 300.0, 200.0);
    let target = rect(410.0, 120.0, 500.0, 400.0);
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin(handle, from, target, t0);
    let steps = timeline.advance(t0 + Duration::from_secs(10));
    assert_eq!(arrived(&steps), (target, None));
    assert!(timeline.is_empty());
}

#[test]
fn timeline_repeats_of_the_same_target_and_opacity_are_noops() {
    let t0 = Instant::now();
    let handle = win(12);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    let fade = OpacityFade { from: 0.0, to: 1.0 };
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin_with_opacity(handle, from, target, Some(fade), t0);
    let _ = timeline.advance(t0 + Duration::from_millis(50));
    let before = timeline
        .sample_at(handle, t0 + Duration::from_millis(50))
        .expect("active sample");

    // Repeating the identical target and opacity neither restarts the
    // transition nor moves the deadline.
    timeline.begin(
        handle,
        rect(9.0, 9.0, 9.0, 9.0),
        target,
        t0 + Duration::from_millis(50),
    );
    timeline.begin_with_opacity(
        handle,
        rect(9.0, 9.0, 9.0, 9.0),
        target,
        Some(fade),
        t0 + Duration::from_millis(50),
    );
    assert_eq!(
        timeline.next_deadline(),
        Some(t0 + Duration::from_millis(100))
    );
    assert_eq!(
        timeline.sample_at(handle, t0 + Duration::from_millis(50)),
        Some(before)
    );
    let steps = timeline.advance(t0 + Duration::from_millis(100));
    assert_eq!(arrived(&steps), (target, Some(1.0)));
}

#[test]
fn timeline_retarget_continues_from_the_current_visible_frame() {
    let t0 = Instant::now();
    let handle = win(13);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(400.0, 0.0, 100.0, 100.0);
    let second = rect(0.0, 300.0, 100.0, 100.0);
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin(handle, from, first, t0);
    let _ = timeline.advance(t0 + Duration::from_millis(50));
    let half = timeline
        .sample_at(handle, t0 + Duration::from_millis(50))
        .expect("sample at retarget")
        .frame;
    assert_close(half.origin.x, 400.0 * 0.8722017480412668, "mid flight");

    let retarget_at = t0 + Duration::from_millis(50);
    timeline.begin(handle, from, second, retarget_at);
    let restart = moving_frame(&timeline.advance(retarget_at));
    assert_eq!(restart, half, "retarget must not jump back to the origin");
    assert_eq!(
        timeline.next_deadline(),
        Some(retarget_at + Duration::from_millis(100))
    );

    let mid = moving_frame(&timeline.advance(retarget_at + Duration::from_millis(50)));
    assert!(
        mid.origin.x < half.origin.x,
        "x moves toward the new target"
    );
    assert!(
        mid.origin.y > half.origin.y,
        "y moves toward the new target"
    );

    let (landed, _) = arrived(&timeline.advance(retarget_at + Duration::from_millis(100)));
    assert_eq!(landed, second, "retarget lands the newest target exactly");
    assert!(timeline.is_empty());
}

#[test]
fn timeline_opacity_rides_the_same_eased_progress_as_the_frame() {
    let t0 = Instant::now();
    let handle = win(14);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    let fade = OpacityFade { from: 1.0, to: 0.0 };
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin_with_opacity(handle, from, target, Some(fade), t0);
    assert_eq!(moving_opacity(&timeline.advance(t0)), Some(1.0));
    let at_50 = moving_opacity(&timeline.advance(t0 + Duration::from_millis(50)));
    assert_close(
        at_50.expect("opacity in flight"),
        1.0 - 0.8722017480412668,
        "opacity at 50ms",
    );
    let (_, final_opacity) = arrived(&timeline.advance(t0 + Duration::from_millis(100)));
    assert_eq!(final_opacity, Some(0.0));

    // A frame retarget keeps the remaining fade from its current value.
    let retarget_at = t0 + Duration::from_millis(40);
    let mut retargeted = FrameTimeline::new(spec(100));
    retargeted.begin_with_opacity(handle, from, target, Some(fade), t0);
    let _ = retargeted.advance(retarget_at);
    let current = retargeted
        .sample_at(handle, retarget_at)
        .expect("sample at retarget");
    retargeted.begin(handle, from, rect(0.0, 200.0, 100.0, 100.0), retarget_at);
    let after = retargeted
        .sample_at(handle, retarget_at)
        .expect("sample immediately after retarget");
    assert_eq!(after.opacity, current.opacity);
    let (_, landed_opacity) =
        arrived(&retargeted.advance(retarget_at + Duration::from_millis(100)));
    assert_eq!(landed_opacity, Some(0.0));
}

#[test]
fn timeline_interrupt_stops_and_resume_continues_from_the_interrupted_frame() {
    let t0 = Instant::now();
    let handle = win(15);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    let fade = OpacityFade { from: 0.0, to: 1.0 };
    let mut timeline = FrameTimeline::new(spec(100));
    timeline.begin_with_opacity(handle, from, target, Some(fade), t0);
    let _ = timeline.advance(t0 + Duration::from_millis(50));
    let interrupted_at = t0 + Duration::from_millis(50);
    let visible = timeline
        .sample_at(handle, interrupted_at)
        .expect("visible sample");

    let interrupted = timeline
        .interrupt(handle, interrupted_at)
        .expect("in-flight window interrupted");
    assert_eq!(interrupted.window, handle);
    assert_eq!(interrupted.frame, visible.frame);
    assert_eq!(interrupted.target, target);
    let fade_after = interrupted.opacity.expect("remaining opacity fade");
    assert_eq!(fade_after.from, visible.opacity.expect("current opacity"));
    assert_eq!(fade_after.to, 1.0);
    assert!(!timeline.is_active(handle));
    assert!(timeline.advance(t0 + Duration::from_millis(60)).is_empty());

    let newest = rect(0.0, 250.0, 200.0, 100.0);
    timeline.resume(interrupted, newest, interrupted_at);
    let restart = timeline.advance(interrupted_at);
    assert_eq!(
        moving_frame(&restart),
        visible.frame,
        "resume begins where the interruption stopped"
    );
    assert_eq!(moving_opacity(&restart), visible.opacity);
    let (landed, opacity) = arrived(&timeline.advance(interrupted_at + Duration::from_millis(100)));
    assert_eq!(landed, newest);
    assert_eq!(opacity, Some(1.0));
    assert!(timeline.is_empty());
}

#[test]
fn timeline_step_sequence_is_reproducible_for_identical_inputs() {
    fn run(t0: Instant) -> Vec<TimelineFrame> {
        let handle = win(16);
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let mut timeline = FrameTimeline::new(spec(100));
        timeline.begin_with_opacity(
            handle,
            from,
            rect(400.0, 0.0, 100.0, 100.0),
            Some(OpacityFade { from: 0.0, to: 1.0 }),
            t0,
        );
        let mut steps = Vec::new();
        for step in 0..=6 {
            steps.extend(timeline.advance(t0 + Duration::from_millis(step * 20)));
        }
        let retarget_at = t0 + Duration::from_millis(120);
        timeline.begin(handle, from, rect(0.0, 300.0, 100.0, 100.0), retarget_at);
        for step in (6..=12).map(|step| t0 + Duration::from_millis(step * 20)) {
            steps.extend(timeline.advance(step));
        }
        steps
    }

    let t0 = Instant::now();
    let first = run(t0);
    let second = run(t0);
    assert_eq!(first, second, "identical input sequences reproduce exactly");
    let shifted = run(t0 + Duration::from_secs(7 * 60 * 60));
    assert_eq!(
        first, shifted,
        "injected absolute time must not change the output"
    );
}
