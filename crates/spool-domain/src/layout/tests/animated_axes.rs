//! Per-frame axis classification and the animation write guard (ADR-0046).
//!
//! A layout pass hands the window to the engine's timeline with one
//! whole-frame animated intent; the per-frame axes are the timeline's
//! decision, and the landing write is pixel-exact. The old staged
//! size leg (`AnimatedWritePlan`) is retired.

use super::support::{Fixture, fixture};
use crate::layout::LayoutMemory;
use crate::{
    LAYOUT_TRANSITION_ECHO_EXEMPTION, LayoutEffect, LogicalWindowId, ORIGIN_TOLERANCE, Rect,
    SIZE_TOLERANCE, TransitionKind, WindowLimits, WriteAxes, frame_write_axes, landing_write_axes,
};
use std::time::{Duration, Instant};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// An origin-only change writes the position axis alone.
#[test]
fn a_position_only_change_writes_the_position_axis_alone() {
    assert_eq!(
        frame_write_axes(
            rect(0.0, 0.0, 800.0, 600.0),
            rect(400.0, 300.0, 800.0, 600.0)
        ),
        Some(WriteAxes::PositionOnly)
    );
}

/// A size-only change writes the size axis alone.
#[test]
fn a_size_only_change_writes_the_size_axis_alone() {
    assert_eq!(
        frame_write_axes(rect(0.0, 0.0, 800.0, 600.0), rect(0.0, 0.0, 1000.0, 700.0)),
        Some(WriteAxes::SizeOnly)
    );
}

/// Both axes changed: one whole-frame write, which the platform sends as
/// `size → position → size`.
#[test]
fn a_both_axes_change_is_one_whole_frame_write() {
    assert_eq!(
        frame_write_axes(
            rect(0.0, 0.0, 800.0, 600.0),
            rect(400.0, 300.0, 1000.0, 700.0)
        ),
        Some(WriteAxes::Full)
    );
}

/// Neither axis moved beyond its tolerance: the frame owes no write.
#[test]
fn a_frame_within_tolerance_owes_no_write() {
    assert_eq!(
        frame_write_axes(rect(0.0, 0.0, 800.0, 600.0), rect(0.0, 0.0, 800.0, 600.0)),
        None
    );
}

/// Each axis is judged by its own tolerance, on either of its components.
#[test]
fn each_axis_is_judged_by_its_own_tolerance_on_either_component() {
    let from = rect(0.0, 0.0, 800.0, 600.0);
    let (origin, size) = (ORIGIN_TOLERANCE, SIZE_TOLERANCE);
    assert_eq!(
        frame_write_axes(from, rect(origin, -origin, 800.0 + size, 600.0 - size)),
        None
    );
    assert_eq!(
        frame_write_axes(from, rect(0.0, origin + 0.05, 800.0 + size, 600.0)),
        Some(WriteAxes::PositionOnly)
    );
    assert_eq!(
        frame_write_axes(from, rect(origin, 0.0, 800.0, 600.0 + size + 0.05)),
        Some(WriteAxes::SizeOnly)
    );
    assert_eq!(
        frame_write_axes(from, rect(origin + 0.05, 0.0, 800.0, 600.0 + size + 0.05)),
        Some(WriteAxes::Full)
    );
}

/// The landing write is strict: the end check lands the exact target.
#[test]
fn the_landing_write_is_pixel_exact() {
    let from = rect(0.0, 0.0, 800.0, 600.0);
    let target = rect(400.0, 300.0, 1000.0, 700.0);
    let almost = rect(399.5, 300.0, 1000.0, 700.0);
    assert_eq!(
        landing_write_axes(almost, target),
        Some(WriteAxes::PositionOnly)
    );
    assert_eq!(landing_write_axes(from, target), Some(WriteAxes::Full));
    assert_eq!(landing_write_axes(target, target), None);
}

/// The one animated `WriteIntent` construction site (`write_effect`) sends a
/// whole-frame intent — the timeline, not the pass, decides the axis of each
/// frame — and an instant write stays a whole-frame write too.
#[test]
fn the_animated_write_effect_sends_a_whole_frame_intent() {
    let id = LogicalWindowId(5_145_001);
    let fixture = fixture(id, WindowLimits::unconstrained());
    let Fixture { writer, state, .. } = &fixture;
    let target = rect(400.0, 300.0, 1000.0, 700.0);

    crate::layout::effect::write_effect(
        id,
        LayoutEffect::PlaceRealWindow(target),
        crate::layout::effect::WriteNote::whole_frame(None, TransitionKind::Instant),
        writer,
        &crate::layout::tests::support::RecordingDiagnostics::default(),
        &mut Default::default(),
    )
    .expect("the fake writer accepts the animated write");
    assert_eq!(
        state
            .borrow()
            .intents
            .last()
            .map(|(_, intent)| intent.axes()),
        Some(WriteAxes::Full),
        "the placement is a whole-frame intent"
    );
    assert_eq!(
        state.borrow().writes,
        vec![(id, target)],
        "the real write is one ordinary placement"
    );
    assert!(
        state.borrow().animated_writes.is_empty(),
        "no AX animation track exists"
    );
}

/// An animation guard holds the compositor cross-check while the Frame
/// Animation owns the window, and releases it when the timeline ends.
#[test]
fn an_animation_guard_holds_and_releases_the_compositor_check() {
    let id = LogicalWindowId(5_145_003);
    let mut memory = LayoutMemory::default();
    let effect = LayoutEffect::PlaceRealWindow(rect(0.0, 0.0, 800.0, 600.0));
    let now = Instant::now();
    memory.record_applied(id, effect);
    memory.confirm_compositor(id, effect);
    assert!(
        !memory.compositor_check_due(id, effect, now),
        "the compositor confirmed the write: nothing is due"
    );

    memory.arm_animation_guard(id, now + LAYOUT_TRANSITION_ECHO_EXEMPTION);
    assert!(
        !memory.compositor_check_due(id, effect, now),
        "the guard holds the check while the timeline is in flight"
    );
    memory.clear_animation_guard(id);
    assert!(
        !memory.compositor_check_due(id, effect, now),
        "the confirmed frame stays confirmed after the guard is cleared"
    );
    let next = LayoutEffect::PlaceRealWindow(rect(0.0, 0.0, 700.0, 600.0));
    memory.record_applied(id, next);
    assert!(
        memory.compositor_check_due(id, next, now),
        "a new write owes the compositor one check"
    );
    memory.arm_animation_guard(id, now - Duration::from_millis(1));
    let expired = memory.expired_animation_guards(now);
    assert_eq!(expired, vec![id], "the orphaned guard expires");
}
