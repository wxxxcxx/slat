//! Frame Animation (ADR-0046, ticket 02): the engine-driven per-frame layout
//! transition.
//!
//! - a 220 ms timeline writes interpolated frames on the engine loop and
//!   lands exactly on the target;
//! - each frame writes only the axes that changed;
//! - one frame writes at most two windows (the measured exchange cost);
//! - the end check reads back, rewrites a miss within the bound, then reports
//!   once and stops;
//! - an interruption class drops the timeline;
//! - either switch off starts no timeline at all.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::{
    FrameAnimationSpec, FrameTransition, LayoutPassReport, LayoutWindowReason, LayoutWindowStatus,
    TransitionKind, WriteAxes,
};
use std::time::{Duration, Instant};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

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
    let _ = host.scheduler.take_for_tick();
    (host, world)
}

pub(super) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// A one-window report whose animated write covers `from → to`.
pub(super) fn animated_report(window_id: WindowId, from: Rect, to: Rect) -> LayoutPassReport {
    LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id: legacy_surface_to_logical(window_id),
            transition: FrameTransition {
                from: Some(from),
                to,
                kind: TransitionKind::Animated,
            },
            status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
        }],
        ..LayoutPassReport::default()
    }
}

#[allow(dead_code)]
fn instant_report(window_id: WindowId, from: Rect, to: Rect) -> LayoutPassReport {
    LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id: legacy_surface_to_logical(window_id),
            transition: FrameTransition {
                from: Some(from),
                to,
                kind: TransitionKind::Instant,
            },
            status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
        }],
        ..LayoutPassReport::default()
    }
}

fn writes_to(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> usize {
    world
        .borrow()
        .write_axes
        .iter()
        .filter(|(id, _)| *id == window_id)
        .count()
}

pub(super) fn axes_to(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> Vec<WriteAxes> {
    world
        .borrow()
        .write_axes
        .iter()
        .filter(|(id, _)| *id == window_id)
        .map(|(_, axes)| *axes)
        .collect()
}

/// One configured timeline (`frame_config`: 300 ms): many frames, each one
/// moving toward the target, and a final frame that equals the target exactly.
/// The pass itself writes nothing for the window (the frames are the engine
/// loop's job).
#[test]
fn a_layout_transition_writes_frames_and_lands_on_the_target() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    assert!(
        host.frame_animator.owns(id),
        "the animated write starts a timeline"
    );
    assert!(
        world.borrow().write_axes.is_empty(),
        "the pass itself writes no frame: the engine loop does"
    );

    let mut previous = from;
    // The landing write gets one extra frame before the end check reads it
    // back, so the timeline ends on the tick after the duration.
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
        if let Some(frame) = world.borrow().frames.get(&id).copied() {
            if step > 0 {
                assert!(
                    frame.origin.x >= previous.origin.x,
                    "frames advance monotonically: {previous:?} -> {frame:?}"
                );
            }
            previous = frame;
        }
    }
    assert!(
        !host.frame_animator.owns(id),
        "the timeline ends at its duration"
    );
    assert_eq!(
        world.borrow().frames.get(&id).copied(),
        Some(to),
        "the final frame is the exact target"
    );
    assert!(
        writes_to(&world, id) > 2,
        "the configured transition writes more than one frame"
    );
}

/// A position-only transition writes the position axis alone, never the size
/// protocol.
#[test]
fn an_axis_that_does_not_change_is_never_written() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    let duration_ms = host.frame_animation_spec.duration.as_millis() as u64;
    for step in 0..=duration_ms / 10 + 6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(
        axes_to(&world, id)
            .iter()
            .all(|axes| *axes == WriteAxes::PositionOnly),
        "a move never resizes: {:?}",
        axes_to(&world, id)
    );
    assert_eq!(world.borrow().frames.get(&id).copied(), Some(to));
}

/// The budget writes at most two windows per frame; the third waits for the
/// next frame instead of stacking onto this one.
#[test]
fn the_per_frame_budget_limits_two_windows() {
    let (mut host, world) = animated_host();
    let now = Instant::now();
    let space = host.spaces.current_space();
    let ids = [WindowId(1), WindowId(2), WindowId(3)];
    for (index, id) in ids.iter().enumerate() {
        let y = index as f64 * 10.0;
        let from = rect(0.0, y, 100.0, 100.0);
        world.borrow_mut().frames.insert(*id, from);
    }
    let reports: Vec<LayoutPassReport> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            animated_report(
                *id,
                rect(0.0, index as f64 * 10.0, 100.0, 100.0),
                rect(400.0, index as f64 * 10.0, 100.0, 100.0),
            )
        })
        .collect();
    for report in &reports {
        host.register_frame_animations(report, space, false, &BTreeSet::new(), now);
    }
    world.borrow_mut().write_axes.clear();

    // One step past the start: the first frame at `t = 0` has nothing to
    // move, so it owes no write at all.
    host.advance_frame_animations(now + Duration::from_millis(5));
    let first_frame = world.borrow().write_axes.len();
    assert_eq!(first_frame, 2, "one frame spends the two-window budget");
    // The next frame continues where the budget stopped: the third window
    // is written instead of starving behind the first two.
    host.advance_frame_animations(now + Duration::from_millis(50));
    assert!(
        writes_to(&world, WindowId(3)) > 0,
        "the third window is written on the next frame"
    );
}

/// The end check reads the WindowServer frame back: a window that stops short
/// is rewritten within the bound and then reported once and stopped.
#[test]
fn the_end_check_rewrites_a_miss_within_the_bound_then_stops() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();
    // Every write claims success but the compositor keeps reporting the start
    // frame, the way a clamped or refusing application behaves.
    world.borrow_mut().window_server_frames.insert(id, from);

    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    for step in 0..=22 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(
        host.frame_animator.owns(id),
        "the landing write waits one frame before the end check reads it"
    );
    // Each end check that misses spends one bounded repair attempt. The
    // timeline must end inside a handful of frames, never loop.
    let mut ticks = 0;
    while host.frame_animator.owns(id) && ticks < 12 {
        host.advance_frame_animations(now + Duration::from_millis(400 + ticks * 20));
        ticks += 1;
    }
    assert!(
        !host.frame_animator.owns(id),
        "the bound ends the timeline instead of looping after {ticks} ticks"
    );
    let diagnostics = host.desktop_diagnostics.0.borrow().clone();
    let degraded = diagnostics
        .iter()
        .filter(|event| event.message == "frame animation degraded")
        .collect::<Vec<_>>();
    assert_eq!(
        degraded.len(),
        1,
        "a clamped window reports one degradation, not one per pass: {diagnostics:?}"
    );
    assert_eq!(
        degraded[0].fields.get("reason").map(String::as_str),
        Some("clamped"),
        "the diagnostic names the size limits, not a generic failure"
    );
    assert_eq!(
        degraded[0].fields.get("attempts").map(String::as_str),
        Some("2"),
        "the bounded repair is spent before the degradation"
    );
    let total = writes_to(&world, id);
    assert!(
        total < 40,
        "the repair is bounded, not a loop: {total} writes"
    );
}

/// A layout pass that runs while a timeline is in flight leaves the window
/// alone: its intermediate frame is not a mismatch and not a target.
#[test]
fn a_settled_pass_leaves_an_in_flight_window_alone() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    let from = rect(screen.origin.x, screen.origin.y, 200.0, 150.0);
    let to = rect(screen.origin.x, screen.origin.y, 400.0, 300.0);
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
    world.borrow_mut().write_axes.clear();

    let report = run_settled_pass_on_engine(&mut host, None, screen);
    assert!(
        report
            .window_results
            .iter()
            .all(|result| result.window_id != legacy_surface_to_logical(id)
                || result.transition.kind == TransitionKind::Instant),
        "the guarded window is not handed a new transition"
    );
    assert!(
        writes_to(&world, id) == 0,
        "no settled write fights the timeline"
    );
}

/// Tiling off is an interruption class: the timeline stops without writing.
#[test]
fn an_interruption_stops_the_timeline() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    host.register_frame_animations(
        &animated_report(id, from, rect(400.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    world.borrow_mut().write_axes.clear();

    host.desktop_io_enabled = false;
    host.advance_frame_animations(now + Duration::from_millis(20));
    assert!(
        host.frame_animator.is_empty(),
        "the interruption drops the timeline"
    );
    assert_eq!(
        world.borrow().write_axes.len(),
        0,
        "a stopped timeline writes no frame"
    );
}

/// Either switch off starts no timeline at all: the pass writes instant.
#[test]
fn both_switches_off_mean_zero_frame_writes() {
    for config in [
        LayoutConfig {
            window_frame_animation: false,
            ..frame_config()
        },
        LayoutConfig {
            layout_transition_animation: false,
            ..frame_config()
        },
    ] {
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(TestStandIns::default()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        host.start();
        let _ = host.scheduler.take_for_tick();
        let display = host.target_display().expect("a target display");
        let screen = display.visible_frame;
        for window_id in [WindowId(1), WindowId(2)] {
            world.borrow_mut().frames.insert(
                window_id,
                rect(screen.origin.x + 10.0, screen.origin.y + 10.0, 300.0, 200.0),
            );
        }
        world.borrow_mut().write_axes.clear();
        world.borrow_mut().events.borrow_mut().clear();
        host.apply_layout_for(&display, spool_domain::PassOrigin::Command);
        assert!(
            host.frame_animator.is_empty(),
            "no timeline starts with the animation switched off"
        );
        assert!(
            !world
                .borrow()
                .events
                .borrow()
                .iter()
                .any(|event| event.starts_with("animated-write:")),
            "no animated write reaches the window"
        );
    }
}

/// An animated pass hands the window to the timeline instead of writing the
/// target: the pass reports the window written, the writer records nothing.
#[test]
fn an_animated_pass_defers_the_write_to_the_timeline() {
    let (mut host, world) = animated_host();
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for window_id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            window_id,
            rect(screen.origin.x + 10.0, screen.origin.y + 10.0, 300.0, 200.0),
        );
    }
    world.borrow_mut().write_axes.clear();
    world.borrow_mut().events.borrow_mut().clear();
    host.apply_layout_for(&display, spool_domain::PassOrigin::Command);
    let animated = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.starts_with("animated-write:"))
        .count();
    assert_eq!(animated, 0, "the pass never writes the animated target");
    assert!(
        !host.frame_animator.is_empty(),
        "the pass registers a timeline instead"
    );
}

/// The timeline the engine runs is the spec its configuration resolves to; the
/// engine loop's own rate is its frame-rate ceiling.
#[test]
fn the_engine_runs_the_domain_frame_spec() {
    let (host, _) = animated_host();
    let spec = host.frame_animation_spec;
    assert_eq!(
        spec,
        FrameAnimationSpec::from_layout_config(&frame_config())
            .expect("the frame-actor config keeps animation on")
    );
    assert_eq!(
        spec.duration,
        Duration::from_millis(u64::from(frame_config().layout_transition_duration_ms))
    );
    assert_eq!(
        host.spaces.config().loop_hz,
        60,
        "the loop rate caps the frame rate"
    );
}

/// `layoutTransitionDurationMs = 0` is the same "no animation" answer as
/// `layoutTransitionAnimation = false`: the engine resolves no spec, and even
/// an `Animated` transition lands in one write instead of interpolating.
#[test]
fn a_zero_duration_resolves_to_no_frame_timeline() {
    let config = LayoutConfig {
        layout_transition_duration_ms: 0,
        ..frame_config()
    };
    assert!(
        FrameAnimationSpec::from_layout_config(&config).is_none(),
        "a zero duration disables animation"
    );
    let (mut host, world, _) = host_with_state_and_config(
        config,
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    assert_eq!(
        host.frame_animation_spec,
        FrameAnimationSpec::DISABLED,
        "the engine holds the disabled (zero-duration) timeline"
    );

    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();
    host.register_frame_animations(
        &animated_report(id, from, to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    // The landing write happens on the first due frame; the end check reads it
    // back on the next one, exactly like a configured timeline.
    host.advance_frame_animations(now + Duration::from_millis(50));
    host.advance_frame_animations(now + Duration::from_millis(70));
    assert!(
        !host.frame_animator.owns(id),
        "a disabled timeline ends after its one landing write"
    );
    assert_eq!(
        world.borrow().write_axes.len(),
        1,
        "the target lands in one write, not a per-frame interpolation"
    );
    assert_eq!(world.borrow().frames.get(&id).copied(), Some(to));
}

/// A window that leaves management (vanish / minimize / hide / terminate /
/// forget) drops its timeline and releases its write guard.
#[test]
fn a_window_leaving_management_drops_its_timeline_and_guard() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    host.register_frame_animations(
        &animated_report(id, from, rect(400.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    assert!(host.frame_animator.owns(id));

    host.retain_frame_animations_for_kept_windows(&BTreeSet::new());
    assert!(
        !host.frame_animator.owns(id),
        "a window that left management owns no timeline"
    );
    let guard = host
        .spaces
        .layout_memory_mut_for_space(space)
        .and_then(|memory| memory.animation_guard_until(legacy_surface_to_logical(id)));
    assert!(
        guard.is_none(),
        "the dropped timeline releases the window's write guard"
    );
}

/// Leaving the visible Spaces (a Space switch, an unreadable inventory) drops
/// every timeline whose Space is no longer visible.
#[test]
fn a_timeline_outside_the_visible_spaces_is_dropped() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    host.register_frame_animations(
        &animated_report(id, from, rect(400.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    assert!(host.frame_animator.owns(id));

    host.retain_frame_animations_in_visible_spaces(&BTreeSet::new());
    assert!(
        !host.frame_animator.owns(id),
        "a window on a Space that is no longer visible owns no timeline"
    );
}

/// Neither the slot drag nor the Split Handle drag may keep a timeline
/// running: the gesture owns the frames from its first press.
#[test]
fn a_gesture_that_owns_the_frames_stops_the_timeline() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    host.register_frame_animations(
        &animated_report(id, from, rect(400.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    world.borrow_mut().write_axes.clear();

    // The two gesture entries call this same body before their first pass.
    host.cancel_frame_animations("slot drag started");
    assert!(host.frame_animator.is_empty());
    assert_eq!(
        world.borrow().write_axes.len(),
        0,
        "a stopped gesture timeline writes no frame"
    );
}

/// The rate ladder is capped by the display's measured refresh rate (ADR-0046
/// §2): a 120 Hz panel lets it climb past the engine loop rate, an unreadable
/// rate falls back to the loop rate and never leaves it.
#[test]
fn the_frame_rate_ceiling_comes_from_the_display_refresh_rate() {
    for (refresh_rate_hz, expected_hz) in [(Some(120.0), 120u32), (None, 60u32)] {
        let (mut host, world) = animated_host();
        world.borrow_mut().display_refresh_rate_hz = refresh_rate_hz;
        let id = WindowId(1);
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let now = Instant::now();
        let space = host.spaces.current_space();
        world.borrow_mut().frames.insert(id, from);
        host.register_frame_animations(
            &animated_report(id, from, rect(600.0, 0.0, 100.0, 100.0)),
            space,
            false,
            &BTreeSet::new(),
            now,
        );

        // Position-only frames are cheap, so each one has headroom and the
        // ladder climbs while the 220 ms timeline is alive.
        for step in 0..=22 {
            host.advance_frame_animations(now + Duration::from_millis(step * 10));
        }
        assert_eq!(
            host.frame_animation_hz(),
            expected_hz,
            "the ceiling follows the display refresh rate {refresh_rate_hz:?}"
        );
    }
}

/// Ticket 03: a second target while the window is in flight restarts the
/// timeline from the window's current visual frame. The new segment starts
/// where the user sees the window, not at the original `from` and not at the
/// old target.
#[test]
fn a_retarget_starts_from_the_current_visual_frame() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first_to = rect(400.0, 0.0, 100.0, 100.0);
    let newest = rect(900.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();
    host.register_frame_animations(
        &animated_report(id, from, first_to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    for step in 1..=6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    let visual = world
        .borrow()
        .frames
        .get(&id)
        .copied()
        .expect("a mid-flight frame was written");
    assert!(
        visual.origin.x > from.origin.x && visual.origin.x < first_to.origin.x,
        "the timeline is mid-flight: {visual:?}"
    );

    let retarget_at = now + Duration::from_millis(60);
    host.register_frame_animations(
        &animated_report(id, visual, newest),
        space,
        false,
        &BTreeSet::new(),
        retarget_at,
    );
    let animation = host.frame_animation(id).expect("one timeline");
    assert_eq!(
        animation.origin_frame(),
        visual,
        "the new segment starts on the current visual frame"
    );
    assert_eq!(animation.target_frame(), newest, "the newest target wins");
    assert_eq!(
        animation.queued_target(),
        None,
        "a readable visual frame applies the retarget at once"
    );
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([id]),
        "one window keeps exactly one timeline"
    );

    let mut previous = visual;
    for step in 1..=40 {
        host.advance_frame_animations(retarget_at + Duration::from_millis(step * 10));
        if let Some(frame) = world.borrow().frames.get(&id).copied() {
            assert!(
                frame.origin.x >= previous.origin.x,
                "the retargeted frames never rewind: {previous:?} -> {frame:?}"
            );
            previous = frame;
        }
    }
    assert!(!host.frame_animator.owns(id), "the timeline ends");
    assert_eq!(
        world.borrow().frames.get(&id).copied(),
        Some(newest),
        "the retarget lands the newest target exactly"
    );
}

/// Ticket 03's degradation: an unreadable visual frame keeps the running
/// segment, queues the newest target behind it, and reports the fallback once
/// per segment. The continuation then starts from the landing frame.
#[test]
fn an_unreadable_visual_frame_finishes_the_segment_then_starts_from_its_landing() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first_to = rect(400.0, 0.0, 100.0, 100.0);
    let newer = rect(600.0, 0.0, 100.0, 100.0);
    let newest = rect(900.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().window_server_unreadable.insert(id);
    host.register_frame_animations(
        &animated_report(id, from, first_to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    for step in 1..=6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    let retarget_at = now + Duration::from_millis(60);
    host.register_frame_animations(
        &animated_report(id, first_to, newer),
        space,
        false,
        &BTreeSet::new(),
        retarget_at,
    );
    let animation = host.frame_animation(id).expect("the segment keeps running");
    assert_eq!(
        animation.target_frame(),
        first_to,
        "the current segment keeps its own target"
    );
    assert_eq!(
        animation.queued_target(),
        Some(newer),
        "the newest target waits behind the segment"
    );
    assert!(animation.fallback_reported(), "the fallback is visible");
    // A second unreadable retarget inside the same segment must not repeat the
    // line: the diagnostic is bounded per segment.
    host.register_frame_animations(
        &animated_report(id, first_to, newest),
        space,
        false,
        &BTreeSet::new(),
        retarget_at + Duration::from_millis(10),
    );
    let retarget_lines = host
        .desktop_diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "frame animation retarget without a visual frame")
        .count();
    assert_eq!(
        retarget_lines, 1,
        "one bounded fallback diagnostic per segment"
    );
    let animation = host.frame_animation(id).expect("one timeline");
    assert_eq!(
        animation.queued_target(),
        Some(newest),
        "latest wins among the queued targets"
    );

    // Finish the first segment: the continuation starts from its landing frame.
    for step in 30..=42 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    let continuation = host
        .frame_animation(id)
        .expect("the queued target starts its own segment");
    assert_eq!(
        continuation.origin_frame(),
        first_to,
        "the continuation starts from the landing frame"
    );
    assert_eq!(continuation.target_frame(), newest);
    assert_eq!(continuation.queued_target(), None);
    for step in 43..=72 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    assert!(!host.frame_animator.owns(id));
    assert_eq!(world.borrow().frames.get(&id).copied(), Some(newest));
}

/// Ticket 03: repeated retargets never accumulate delay or a second record.
/// Each one restarts the clock from the frame on screen, the writes stay
/// monotonic, and exactly one timeline exists per window throughout.
#[test]
fn three_retargets_keep_one_timeline_and_never_rewind() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    world.borrow_mut().write_axes.clear();
    host.register_frame_animations(
        &animated_report(id, from, rect(300.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );

    let mut previous = from;
    for (index, target_x) in [600.0, 900.0, 1200.0].iter().enumerate() {
        let retarget_at = now + Duration::from_millis(40 * (index as u64 + 1));
        for step in 1..=4 {
            let at = now + Duration::from_millis(40 * index as u64 + step * 10);
            host.advance_frame_animations(at);
            if let Some(frame) = world.borrow().frames.get(&id).copied() {
                assert!(
                    frame.origin.x >= previous.origin.x,
                    "a frame rewound before retarget {index}: {previous:?} -> {frame:?}"
                );
                previous = frame;
            }
        }
        let visual = world.borrow().frames.get(&id).copied().unwrap_or(previous);
        let target = rect(*target_x, 0.0, 100.0, 100.0);
        host.register_frame_animations(
            &animated_report(id, visual, target),
            space,
            false,
            &BTreeSet::new(),
            retarget_at,
        );
        let animation = host.frame_animation(id).expect("still one timeline");
        assert_eq!(
            animation.origin_frame(),
            visual,
            "retarget {index} starts on the current visual frame"
        );
        assert_eq!(animation.target_frame(), target);
        assert_eq!(
            host.frame_animator.animated_windows(),
            BTreeSet::from([id]),
            "retarget {index} never stacks a second record"
        );
    }

    let final_at = now + Duration::from_millis(160);
    for step in 1..=40 {
        host.advance_frame_animations(final_at + Duration::from_millis(step * 10));
        if let Some(frame) = world.borrow().frames.get(&id).copied() {
            assert!(
                frame.origin.x >= previous.origin.x,
                "the last segment never rewinds: {previous:?} -> {frame:?}"
            );
            previous = frame;
        }
    }
    assert!(!host.frame_animator.owns(id));
    assert_eq!(
        world.borrow().frames.get(&id).copied(),
        Some(rect(1200.0, 0.0, 100.0, 100.0)),
        "the last target wins"
    );
}

/// Ticket 03: an interruption outranks a retarget. A window leaving
/// management drops the retargeted timeline before it writes another frame.
#[test]
fn an_interruption_outranks_a_retarget() {
    let (mut host, world) = animated_host();
    let id = WindowId(1);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let now = Instant::now();
    let space = host.spaces.current_space();
    world.borrow_mut().frames.insert(id, from);
    host.register_frame_animations(
        &animated_report(id, from, rect(300.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    for step in 1..=3 {
        host.advance_frame_animations(now + Duration::from_millis(step * 10));
    }
    let visual = world.borrow().frames.get(&id).copied().expect("a frame");
    let retarget_at = now + Duration::from_millis(30);
    host.register_frame_animations(
        &animated_report(id, visual, rect(900.0, 0.0, 100.0, 100.0)),
        space,
        false,
        &BTreeSet::new(),
        retarget_at,
    );
    assert!(
        host.frame_animation(id).is_some(),
        "the retarget applied before the interruption"
    );

    world.borrow_mut().write_axes.clear();
    host.retain_frame_animations_for_kept_windows(&BTreeSet::new());
    host.advance_frame_animations(retarget_at + Duration::from_millis(10));
    assert!(
        host.frame_animator.is_empty(),
        "the interruption drops the retargeted timeline"
    );
    assert_eq!(
        world.borrow().write_axes.len(),
        0,
        "a stopped retarget writes no frame"
    );
}
