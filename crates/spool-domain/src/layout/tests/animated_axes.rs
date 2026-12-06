use super::support::{Fixture, fixture};
use crate::layout::LayoutMemory;
use crate::{
    AnimatedWritePlan, LAYOUT_TRANSITION_ECHO_EXEMPTION, LayoutEffect, ORIGIN_TOLERANCE, Rect,
    SIZE_TOLERANCE, TransitionKind, WindowId, WindowLimits, WriteAxes,
    classify_animated_write_axes,
};
use std::time::{Duration, Instant};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn plan(from: Option<Rect>, to: Rect) -> AnimatedWritePlan {
    classify_animated_write_axes(from, to)
}

/// Item #145 ticket 2: an animated write whose origin moved and whose size
/// did not is written as the position axis alone, and owes no second stage.
#[test]
fn an_animated_position_only_change_writes_the_position_axis_alone() {
    assert_eq!(
        plan(
            Some(rect(0.0, 0.0, 800.0, 600.0)),
            rect(400.0, 300.0, 800.0, 600.0)
        ),
        AnimatedWritePlan {
            initial_axes: WriteAxes::PositionOnly,
            needs_size_stage: false,
        }
    );
}

/// An animated write whose size changed and whose origin did not is written
/// as the size axis alone, and owes no second stage.
#[test]
fn an_animated_size_only_change_writes_the_size_axis_alone() {
    assert_eq!(
        plan(
            Some(rect(0.0, 0.0, 800.0, 600.0)),
            rect(0.0, 0.0, 1000.0, 700.0)
        ),
        AnimatedWritePlan {
            initial_axes: WriteAxes::SizeOnly,
            needs_size_stage: false,
        }
    );
}

/// Both axes changed: the position leg goes first and the size leg is
/// staged behind it.
#[test]
fn an_animated_both_axes_change_writes_the_position_first_and_stages_the_size() {
    assert_eq!(
        plan(
            Some(rect(0.0, 0.0, 800.0, 600.0)),
            rect(400.0, 300.0, 1000.0, 700.0)
        ),
        AnimatedWritePlan {
            initial_axes: WriteAxes::PositionOnly,
            needs_size_stage: true,
        }
    );
}

/// Neither axis moved beyond its tolerance: a whole-frame write, no stage.
#[test]
fn an_animated_write_within_tolerance_on_both_axes_is_a_whole_frame_write() {
    assert_eq!(
        plan(
            Some(rect(0.0, 0.0, 800.0, 600.0)),
            rect(0.0, 0.0, 800.0, 600.0)
        ),
        AnimatedWritePlan {
            initial_axes: WriteAxes::Full,
            needs_size_stage: false,
        }
    );
}

/// Each axis is judged by its own tolerance, on either of its components.
#[test]
fn each_axis_is_judged_by_its_own_tolerance_on_either_component() {
    let from = rect(0.0, 0.0, 800.0, 600.0);
    let (origin, size) = (ORIGIN_TOLERANCE, SIZE_TOLERANCE);
    // Inside both tolerances on every component: whole frame.
    assert_eq!(
        plan(
            Some(from),
            rect(origin, -origin, 800.0 + size, 600.0 - size)
        )
        .initial_axes,
        WriteAxes::Full
    );
    // Just past the origin tolerance on y only: position only.
    assert_eq!(
        plan(Some(from), rect(0.0, origin + 0.05, 800.0 + size, 600.0)).initial_axes,
        WriteAxes::PositionOnly
    );
    // Just past the size tolerance on height only: size only.
    assert_eq!(
        plan(Some(from), rect(origin, 0.0, 800.0, 600.0 + size + 0.05)).initial_axes,
        WriteAxes::SizeOnly
    );
    // Just past both: staged.
    assert!(
        plan(
            Some(from),
            rect(origin + 0.05, 0.0, 800.0, 600.0 + size + 0.05)
        )
        .needs_size_stage
    );
}

/// A write with no known start frame has nothing to compare: whole frame.
#[test]
fn an_animated_write_without_a_start_frame_is_a_whole_frame_write() {
    assert_eq!(
        plan(None, rect(400.0, 300.0, 1000.0, 700.0)),
        AnimatedWritePlan {
            initial_axes: WriteAxes::Full,
            needs_size_stage: false,
        }
    );
}

/// The one animated `WriteIntent` construction site (`write_effect`) sends
/// the classified axes; an instant write stays a whole-frame write.
#[test]
fn the_animated_write_effect_sends_the_classified_axes() {
    let id = WindowId(5_145_001);
    let fixture = fixture(id, WindowLimits::unconstrained());
    let Fixture { writer, state, .. } = &fixture;
    let target = rect(400.0, 300.0, 1000.0, 700.0);
    let note = |kind, from| crate::layout::effect::WriteNote {
        title: None,
        kind,
        from,
        axes: crate::WriteAxes::Full,
    };

    crate::layout::effect::write_effect(
        id,
        LayoutEffect::PlaceRealWindow(target),
        note(TransitionKind::Animated, Some(rect(0.0, 0.0, 800.0, 600.0))),
        writer,
        &crate::layout::tests::support::RecordingDiagnostics::default(),
        &mut Default::default(),
    )
    .expect("the fake writer accepts the animated write");
    crate::layout::effect::write_effect(
        id,
        LayoutEffect::PlaceRealWindow(rect(0.0, 0.0, 1200.0, 600.0)),
        note(TransitionKind::Animated, Some(rect(0.0, 0.0, 800.0, 600.0))),
        writer,
        &crate::layout::tests::support::RecordingDiagnostics::default(),
        &mut Default::default(),
    )
    .expect("the fake writer accepts the size-only write");
    crate::layout::effect::write_effect(
        id,
        LayoutEffect::PlaceRealWindow(rect(10.0, 10.0, 1200.0, 700.0)),
        note(TransitionKind::Instant, Some(rect(0.0, 0.0, 800.0, 600.0))),
        writer,
        &crate::layout::tests::support::RecordingDiagnostics::default(),
        &mut Default::default(),
    )
    .expect("the fake writer accepts the instant write");
    assert_eq!(
        state.borrow().animated_write_axes,
        vec![WriteAxes::PositionOnly, WriteAxes::SizeOnly],
        "the animated writes carry their classified axes"
    );
    assert_eq!(
        state.borrow().animated_writes.len(),
        2,
        "the instant write never counts as animated"
    );
}

/// `rearm_tween_exemption` clears the compositor confirmation of the
/// previous write and arms a fresh deadline, exactly as a pass-written
/// window gets.
#[test]
fn rearming_a_tween_exemption_clears_the_compositor_confirmation() {
    let id = WindowId(5_145_003);
    let mut memory = LayoutMemory::default();
    let effect = LayoutEffect::PlaceRealWindow(rect(0.0, 0.0, 800.0, 600.0));
    let now = Instant::now();
    memory.record_applied(id, effect);
    memory.confirm_compositor(id, effect);
    assert!(
        !memory.compositor_check_due(id, effect, now),
        "the compositor confirmed the write: nothing is due"
    );

    memory.rearm_tween_exemption(id, now + LAYOUT_TRANSITION_ECHO_EXEMPTION);
    assert!(
        !memory.compositor_check_due(id, effect, now),
        "the fresh exemption holds the check"
    );
    memory.rearm_tween_exemption(id, now - Duration::from_millis(1));
    assert!(
        memory.compositor_check_due(id, effect, now),
        "once the deadline passes the previous confirmation is gone and the check is due"
    );
    // A window that was never confirmed still reports due after a rearmed
    // deadline expires: the exemption never manufactures a confirmation.
    let other = WindowId(5_145_004);
    memory.rearm_tween_exemption(other, now - Duration::from_millis(1));
    assert!(memory.compositor_check_due(other, effect, now));
}
