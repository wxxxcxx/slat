use super::*;
use crate::layout_presentation::{
    AnimationRoute, CompletionDisposition, PresentationBegin, PresentationDecision,
};
use crate::{AnimationTick, LogicalWindowId, Rect};

pub(super) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

pub(super) fn begin(window_id: LogicalWindowId, from: Rect, to: Rect) -> PresentationBegin {
    PresentationBegin {
        window_id,
        from,
        to,
    }
}

fn park_flight_to(window_id: LogicalWindowId, from: Rect, to: Rect) -> NativeAnim {
    let mut native = NativeAnim::default();
    native.decide(window_id, Some(from), to, AnimationRoute::ParkPath);
    native.began(&[begin(window_id, from, to)]);
    native
}

#[test]
fn park_path_flight_queues_then_drains_then_completes_to_landing() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 300.0, 200.0);
    let mut native = park_flight_to(LogicalWindowId(1), from, to);

    // The queued flight drains exactly once, at the engine loop boundary.
    let pending = native.pending_stand_in_flights();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].window_id, LogicalWindowId(1));
    assert_eq!(pending[0].target, to);
    assert!(native.pending_stand_in_flights().is_empty());
    assert!(!native.is_idle());

    // The completion callback only registers the landing request.
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(1)),
        CompletionDisposition::Land
    );
    assert!(native.animated_windows().any(|id| id == LogicalWindowId(1)));

    // The landing is emitted serially, as a finished tick at the target.
    let tick = native.advance().expect("one landing per boundary");
    assert_eq!(tick.window_id, LogicalWindowId(1));
    assert_eq!(tick.rect, to);
    assert!(tick.finished);
    assert!(native.advance().is_none());

    // A successful landing retires the flight entirely.
    native.notify_landing_outcome(LogicalWindowId(1), true);
    assert!(native.is_idle());
}

#[test]
fn same_target_pass_holds_while_flying_and_after_completion() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(2), from, to);
    let _ = native.pending_stand_in_flights();

    let decision = native.decide(LogicalWindowId(2), Some(from), to, AnimationRoute::ParkPath);
    assert_eq!(decision, PresentationDecision::Hold);

    let _ = native.notify_animation_completed(LogicalWindowId(2));
    let decision = native.decide(LogicalWindowId(2), Some(from), to, AnimationRoute::ParkPath);
    assert_eq!(decision, PresentationDecision::Hold);
}

#[test]
fn different_target_retargets_from_the_current_flight_target() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(200.0, 0.0, 100.0, 100.0);
    let second = rect(400.0, 0.0, 200.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(3), from, first);
    let _ = native.pending_stand_in_flights();

    let decision = native.decide(
        LogicalWindowId(3),
        Some(from),
        second,
        AnimationRoute::ParkPath,
    );
    assert_eq!(
        decision,
        PresentationDecision::Begin {
            from: first,
            running: true,
        }
    );
    native.began(&[begin(LogicalWindowId(3), first, second)]);
    // The episode origin survives the retarget (ADR-0032 restore frame).
    let flight = native.flight(LogicalWindowId(3)).expect("flight");
    assert_eq!(flight.origin, from);
    assert_eq!(flight.target, second);
    // The queued replacement re-drains as a fresh flight.
    assert_eq!(native.pending_stand_in_flights().len(), 1);
}

#[test]
fn refused_landing_drops_the_flight_and_the_next_pass_reroutes_fresh() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(4), from, to);
    let _ = native.pending_stand_in_flights();
    let _ = native.notify_animation_completed(LogicalWindowId(4));
    assert_eq!(
        native.advance().expect("landing request"),
        AnimationTick {
            window_id: LogicalWindowId(4),
            rect: to,
            finished: true,
        }
    );

    // The landing write is refused: the stand-in stays at the target and
    // the flight drops, so the next pass re-routes from live facts — the
    // parked real window reads offscreen and the settled pass writes it
    // directly (ADR-0044 §4, the legacy convergence).
    native.notify_landing_outcome(LogicalWindowId(4), false);
    assert!(native.flight(LogicalWindowId(4)).is_none());
    assert!(native.is_idle());
    let decision = native.decide(LogicalWindowId(4), Some(from), to, AnimationRoute::ParkPath);
    assert_eq!(
        decision,
        PresentationDecision::Begin {
            from,
            running: false
        }
    );
}

#[test]
fn interrupt_returns_the_episode_origin_and_newest_target() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(200.0, 0.0, 100.0, 100.0);
    let second = rect(400.0, 0.0, 200.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(5), from, first);
    let _ = native.pending_stand_in_flights();
    let _ = native.decide(
        LogicalWindowId(5),
        Some(from),
        second,
        AnimationRoute::ParkPath,
    );
    native.began(&[begin(LogicalWindowId(5), first, second)]);

    let interruption = native.interrupt(LogicalWindowId(5)).expect("interruption");
    assert_eq!(interruption.origin, from);
    assert_eq!(interruption.target, second);
    assert!(native.is_idle());
    assert!(native.interrupt(LogicalWindowId(5)).is_none());
}

#[test]
fn hover_flight_completes_without_a_landing_request() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    native.decide(
        LogicalWindowId(6),
        Some(from),
        to,
        AnimationRoute::StandInFlight,
    );
    native.began(&[begin(LogicalWindowId(6), from, to)]);
    let _ = native.pending_stand_in_flights();

    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(6)),
        CompletionDisposition::Resident
    );
    assert!(native.advance().is_none());
    // The resident cover retired on completion; a later pass seeing the same
    // target starts a fresh flight record through the same accommodation route.
    let decision = native.decide(
        LogicalWindowId(6),
        Some(from),
        to,
        AnimationRoute::StandInFlight,
    );
    assert_eq!(
        decision,
        PresentationDecision::Begin {
            from,
            running: false
        }
    );
}

#[test]
fn stale_completion_callback_is_ignored() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(7), from, to);
    // Complete before the flight was ever drained: the platform cannot
    // have animated it, so the callback is stale.
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(7)),
        CompletionDisposition::Unknown
    );
    assert!(native.advance().is_none());
}

#[test]
fn abandon_removes_flight_and_queued_landing() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(8), from, to);
    let _ = native.pending_stand_in_flights();
    let _ = native.notify_animation_completed(LogicalWindowId(8));

    native.abandon(LogicalWindowId(8));
    assert!(native.is_idle());
    assert!(native.advance().is_none());
}

#[test]
fn direct_write_route_writes_without_touching_flight_state() {
    let mut native = NativeAnim::default();
    let decision = native.decide(
        LogicalWindowId(9),
        Some(rect(0.0, 0.0, 100.0, 100.0)),
        rect(10.0, 10.0, 100.0, 100.0),
        AnimationRoute::DirectWrite,
    );
    assert_eq!(decision, PresentationDecision::Write);
    assert!(native.is_idle());
}

#[test]
fn landing_queue_serializes_two_completions() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to_a = rect(200.0, 0.0, 100.0, 100.0);
    let to_b = rect(400.0, 0.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    native.decide(
        LogicalWindowId(10),
        Some(from),
        to_a,
        AnimationRoute::ParkPath,
    );
    native.decide(
        LogicalWindowId(11),
        Some(from),
        to_b,
        AnimationRoute::ParkPath,
    );
    native.began(&[
        begin(LogicalWindowId(10), from, to_a),
        begin(LogicalWindowId(11), from, to_b),
    ]);
    let _ = native.pending_stand_in_flights();
    let _ = native.notify_animation_completed(LogicalWindowId(11));
    let _ = native.notify_animation_completed(LogicalWindowId(10));

    // Completion order, one landing per boundary (ADR-0044 §3).
    assert_eq!(native.advance().unwrap().window_id, LogicalWindowId(11));
    assert_eq!(native.advance().unwrap().window_id, LogicalWindowId(10));
    assert!(native.advance().is_none());
}

#[test]
fn retarget_drops_the_stale_landing_request() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to_a = rect(200.0, 0.0, 100.0, 100.0);
    let to_b = rect(400.0, 0.0, 100.0, 100.0);
    let mut native = park_flight_to(LogicalWindowId(12), from, to_a);
    let _ = native.pending_stand_in_flights();
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(12)),
        CompletionDisposition::Land
    );

    // A pass retargets before the boundary drains the landing: the old
    // landing request is obsolete. Without the cleanup the next boundary
    // would land the real window at the newest target while the
    // retargeted flight has only just started (mid-flight landing).
    let decision = native.decide(
        LogicalWindowId(12),
        Some(from),
        to_b,
        AnimationRoute::ParkPath,
    );
    assert!(matches!(decision, PresentationDecision::Begin { .. }));
    native.began(&[begin(LogicalWindowId(12), to_a, to_b)]);
    assert!(native.advance().is_none());

    // The new flight completes and lands once, at the newest target.
    let _ = native.pending_stand_in_flights();
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(12)),
        CompletionDisposition::Land
    );
    let tick = native.advance().expect("one landing for the new flight");
    assert_eq!(tick.window_id, LogicalWindowId(12));
    assert_eq!(tick.rect, to_b);
    assert!(native.advance().is_none());
}

#[test]
fn completed_hover_lands_when_the_target_fits_again() {
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let to = rect(200.0, 0.0, 100.0, 100.0);
    let mut native = NativeAnim::default();
    // A stand-in-start flight whose target does not fit ends resident: the
    // stand-in carries the window at the target, no identity switch.
    native.decide(LogicalWindowId(13), None, to, AnimationRoute::StandInFlight);
    native.began(&[begin(LogicalWindowId(13), from, to)]);
    let _ = native.pending_stand_in_flights();
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(13)),
        CompletionDisposition::Resident
    );
    assert!(native.advance().is_none());

    // The blocking window moves away: a fresh pass with a fitting route starts
    // a landing flight from the resident cover toward the same target.
    let decision = native.decide(
        LogicalWindowId(13),
        Some(to),
        to,
        AnimationRoute::StandInFlightWithLanding,
    );
    assert_eq!(
        decision,
        PresentationDecision::Begin {
            from: to,
            running: false
        }
    );
    native.began(&[begin(LogicalWindowId(13), to, to)]);
    let _ = native.pending_stand_in_flights();
    assert_eq!(
        native.notify_animation_completed(LogicalWindowId(13)),
        CompletionDisposition::Land
    );
    let tick = native
        .advance()
        .expect("the fitting flight queues a landing");
    assert_eq!(tick.window_id, LogicalWindowId(13));
    assert_eq!(tick.rect, to);
    assert!(tick.finished);
    native.notify_landing_outcome(LogicalWindowId(13), true);
    assert!(native.is_idle());
}
