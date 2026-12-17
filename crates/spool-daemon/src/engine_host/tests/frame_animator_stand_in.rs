//! Item #155: the stand-in windows ride the engine's frame timeline.
//!
//! A stand-in is Spool's own `NSWindow`, so it needs no AX write and no end
//! check: one direct `setFrame` per tick. What the ticket pins is that this
//! tick is *the same tick* as the real windows' AX frames — same `now`, same
//! `FrameAnimationSpec`, same end; each write path holds its own per-tick
//! write budget, so the stand-in's writes cannot starve the real window
//! (Item #167) — and that every interruption class stops both sides together
//! (ADR-0046 as amended by Item #155; ADR-0044 §2's AppKit animation is gone).

use super::*;
use spool_domain::LogicalWindowId;
use spool_domain::{FrameAnimationSpec, frame_write_operations};
use std::time::{Duration, Instant};

type Host = EngineHost<TestDesktop, TestWriter, TestDiagnostics>;

/// The per-tick write budget each write path holds on its own (ADR-0046
/// Amendment: counted in write operations, not windows; Item #167 split it
/// between the stand-in side and the real windows).
const BUDGET: usize = FrameAnimationSpec::LAYOUT_TRANSITION.max_writes_per_frame;

/// A host whose stand-in side records every per-tick frame it is given.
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
    (host, world, standins)
}

/// One move-only segment: x moves, size stays. A single-axis frame is one
/// write operation, so the per-tick arithmetic below stays readable.
fn move_segment(x: f64) -> (Rect, Rect) {
    (
        frame_animator::rect(x, 100.0, 300.0, 200.0),
        frame_animator::rect(x + 240.0, 100.0, 300.0, 200.0),
    )
}

fn real_operations_since(world: &Rc<RefCell<TestWorld>>, from: usize) -> usize {
    let axes = world.borrow();
    axes.write_axes[from..]
        .iter()
        .map(|(_, axes)| frame_write_operations(*axes))
        .sum()
}

/// The acceptance's core claim: in one tick the real window's AX frame and
/// the stand-in's direct frame both appear — one timeline, two write paths.
#[test]
fn a_real_window_and_a_stand_in_write_on_the_same_tick() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (real_from, real_to) = move_segment(100.0);
    let (stand_from, stand_to) = move_segment(100.0);
    world.borrow_mut().frames.insert(WindowId(1), real_from);

    let space = host.spaces.current_space();
    host.register_frame_animations(
        &frame_animator::animated_report(WindowId(1), real_from, real_to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    host.start_stand_in_frame_animation(LogicalWindowId(2), stand_from, stand_to, now);
    let stand_in_timeline = host
        .stand_in_frame_animation(LogicalWindowId(2))
        .expect("the stand-in timeline is on the shared animator");
    let real_timeline = host
        .frame_animation(WindowId(1))
        .expect("the real window is on the same animator");
    assert_eq!(
        stand_in_timeline.target_frame(),
        real_timeline.target_frame(),
        "one seam, one target: both sides head for the same rect"
    );
    assert_eq!(stand_in_timeline.origin_frame(), stand_from);

    let mut paired_ticks = 0;
    for step in 1..=8 {
        let writes_before = world.borrow().write_axes.len();
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let real_ops = real_operations_since(&world, writes_before);
        let stand_frames = standins.stand_in_frames.borrow().len() - stand_before;
        assert_eq!(
            stand_frames, 1,
            "the stand-in writes exactly one frame on tick {step}"
        );
        assert!(
            real_ops <= BUDGET,
            "tick {step} spent {real_ops} operations, over the real windows' budget"
        );
        assert!(
            stand_frames <= BUDGET,
            "tick {step} spent {stand_frames} operations, over the stand-in's budget"
        );
        if real_ops == 1 {
            paired_ticks += 1;
        }
    }
    assert!(
        paired_ticks >= 6,
        "the real window and the stand-in wrote together on {paired_ticks} of 8 ticks"
    );
}

/// Frame-for-frame parity: both sides start in the same tick, write the same
/// number of frames, and finish in the same tick on the same rect.
#[test]
fn the_seam_ends_on_the_same_frame_in_the_same_tick() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (real_from, real_to) = move_segment(100.0);
    let (stand_from, stand_to) = move_segment(100.0);
    world.borrow_mut().frames.insert(WindowId(1), real_from);
    let space = host.spaces.current_space();
    host.register_frame_animations(
        &frame_animator::animated_report(WindowId(1), real_from, real_to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    host.start_stand_in_frame_animation(LogicalWindowId(2), stand_from, stand_to, now);

    // One pair per tick: how many stand-in frames and how many real write
    // operations this tick spent. The seam's claim is that both sides move on
    // exactly the same ticks, write the same number of frames, and stop
    // together.
    let mut pairs = Vec::new();
    for step in 1..=80u64 {
        let writes_before = world.borrow().write_axes.len();
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let real_ops = real_operations_since(&world, writes_before);
        let stand_frames = standins.stand_in_frames.borrow().len() - stand_before;
        pairs.push((stand_frames, real_ops));
        assert_eq!(
            stand_frames > 0,
            real_ops > 0,
            "tick {step}: the two sides write on the same ticks ({pairs:?})"
        );
        assert_eq!(
            stand_frames, real_ops,
            "tick {step}: the same frames, the same count"
        );
        if host.frame_animation(WindowId(1)).is_none()
            && host.stand_in_frame_animation(LogicalWindowId(2)).is_none()
        {
            break;
        }
    }
    let moving_ticks = pairs.iter().filter(|(stand, _)| *stand > 0).count();
    assert!(
        moving_ticks >= 8,
        "the seam moves over many ticks: {} of {}",
        moving_ticks,
        pairs.len()
    );
    assert!(
        host.frame_animation(WindowId(1)).is_none()
            && host.stand_in_frame_animation(LogicalWindowId(2)).is_none(),
        "both timelines end together"
    );
    let frames = standins.stand_in_frames.borrow().clone();
    assert_eq!(
        frames.last().map(|(_, rect)| *rect),
        Some(stand_to),
        "the stand-in's last frame is the seam's target: {frames:?}"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(real_to),
        "the real window's last write is the same target"
    );
}

/// Interruption parity: a gesture that takes the frames over stops both sides
/// without moving either of them, and the stopped timeline asks for the
/// flight's landing (the same body the Split Handle press runs).
#[test]
fn a_gesture_stops_both_sides_without_moving_either() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (real_from, real_to) = move_segment(100.0);
    let (stand_from, stand_to) = move_segment(100.0);
    world.borrow_mut().frames.insert(WindowId(1), real_from);
    let space = host.spaces.current_space();
    host.register_frame_animations(
        &frame_animator::animated_report(WindowId(1), real_from, real_to),
        space,
        false,
        &BTreeSet::new(),
        now,
    );
    host.start_stand_in_frame_animation(LogicalWindowId(2), stand_from, stand_to, now);
    for step in 1..=3 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
    }
    let writes_before = world.borrow().write_axes.len();
    let frames_before = standins.stand_in_frames.borrow().len();
    let stand_last = standins
        .stand_in_frames
        .borrow()
        .last()
        .map(|(_, rect)| *rect);
    assert!(
        writes_before > 0 && frames_before > 0,
        "precondition: both sides moved"
    );

    host.settle_frame_animations_for_gesture("a gesture owns the frames");
    assert!(
        host.frame_animation(WindowId(1)).is_none()
            && host.stand_in_frame_animation(LogicalWindowId(2)).is_none(),
        "the gesture stop drops both sides of the seam"
    );
    let writes_after = world.borrow().write_axes.len();
    let frames_after = standins.stand_in_frames.borrow().len();
    assert_eq!((writes_after, frames_after), (writes_before, frames_before));
    assert_eq!(
        standins
            .stand_in_frames
            .borrow()
            .last()
            .map(|(_, rect)| *rect),
        stand_last,
        "the stopped stand-in stays on the frame its last tick wrote"
    );

    // Nothing is left to write: a later tick has no timeline to drive.
    for step in 4..=6 {
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        assert_eq!(world.borrow().write_axes.len(), writes_after);
        assert_eq!(standins.stand_in_frames.borrow().len(), frames_after);
    }
}

/// Each write path holds its own budget (Item #167): neither side spends
/// more operations in a tick than the spec allows, and the stand-in (written
/// first) never consumes the real windows' budget — it cannot starve them.
#[test]
fn each_write_path_holds_its_own_frame_budget() {
    let (mut host, world, standins) = timeline_host();
    let now = Instant::now();
    let (stand_from, stand_to) = move_segment(100.0);
    host.start_stand_in_frame_animation(LogicalWindowId(1), stand_from, stand_to, now);
    let mut real_windows = BTreeSet::new();
    for index in 0..2 {
        let window_id = WindowId(index + 2);
        let (from, to) = move_segment(100.0 + f64::from(index) * 40.0);
        world.borrow_mut().frames.insert(window_id, from);
        host.register_frame_animations(
            &frame_animator::animated_report(window_id, from, to),
            host.spaces.current_space(),
            false,
            &BTreeSet::new(),
            now,
        );
        real_windows.insert(window_id);
    }

    let mut real_written = BTreeSet::new();
    let mut stand_frames = 0usize;
    for step in 1..=8u64 {
        let writes_before = world.borrow().write_axes.len();
        let stand_before = standins.stand_in_frames.borrow().len();
        host.advance_frame_animations(now + Duration::from_millis(step * 20));
        let real_ops = real_operations_since(&world, writes_before);
        let stand_this_tick = standins.stand_in_frames.borrow().len() - stand_before;
        assert_eq!(
            stand_this_tick, 1,
            "tick {step}: the stand-in is never starved"
        );
        assert!(
            real_ops <= BUDGET,
            "tick {step}: {real_ops} real operations over the budget"
        );
        stand_frames += stand_this_tick;
        let axes = world.borrow();
        for (window_id, _) in &axes.write_axes[writes_before..] {
            real_written.insert(*window_id);
        }
    }
    assert_eq!(stand_frames, 8, "the stand-in wrote every tick");
    assert_eq!(
        real_written, real_windows,
        "the real windows' budget is not spent by the stand-in: {real_written:?}"
    );
}

/// `windowFrameAnimation=false`: the pass writes instantly, so neither side
/// starts a timeline — no stand-in frame ever exists.
#[test]
fn animation_off_starts_no_stand_in_timeline() {
    let standins = RecordingEngineStandIns::default();
    let config = LayoutConfig {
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
    let display = host.target_display().expect("the fake display is readable");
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
    assert_eq!(
        decision,
        PresentationDecision::Write,
        "with the frame animation off the write is instant, not a flight"
    );
    assert!(
        host.stand_in_frame_animation(LogicalWindowId(1)).is_none(),
        "no stand-in timeline exists"
    );
    host.advance_frame_animations(Instant::now() + Duration::from_millis(500));
    assert!(
        standins.stand_in_frames.borrow().is_empty(),
        "the stand-in wrote no per-tick frame"
    );
}
