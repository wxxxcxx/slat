//! AppKit-native stand-in animation state (ADR-0044 §3).
//!
//! `NativeAnim` keeps no clock and advances no per-frame timeline: the
//! platform layer interpolates the stand-in's frame with one AppKit animation
//! call, and the completion callback only registers a landing request. The
//! engine loop boundary drains that request serially (ADR-0014: no new
//! threads, timers, or run-loop sources).
//!
//! State per window is a [`FlightState`] with three phases:
//!
//! - [`FlightPhase::Queued`]: the flight is claimed but not yet handed to the
//!   platform; `pending_stand_in_flights` drains it.
//! - [`FlightPhase::Flying`]: the platform is animating; a completion moves
//!   the flight to [`FlightPhase::Completed`].
//! - [`FlightPhase::Completed`]: the stand-in sits at the target rect; the
//!   landing is emitted through `advance` when the flight intended one.

use crate::layout_presentation::{
    AnimationRoute, CompletionDisposition, PresentationBegin, PresentationDecision, StandInFlight,
};
use crate::{AnimationTick, Rect, TransitionInterruption, WindowId};
use std::collections::{BTreeMap, VecDeque};

/// What the park path will do with a flight's endpoint (ADR-0044 §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightIntent {
    /// Land the real window at the endpoint when the flight completes: the
    /// target container accommodated the window when the flight started.
    Land,
    /// The flight only moves the stand-in (retarget, or the container could
    /// not accommodate the window): the next layout pass re-routes from live
    /// facts.
    Hover,
}

/// One window's native flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightState {
    /// The frame the episode started from: a later interruption restores it
    /// (ADR-0032: no rollback except on explicit cancel).
    pub origin: Rect,
    pub target: Rect,
    pub intent: FlightIntent,
    pub phase: FlightPhase,
}

/// The three phases of a native flight (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightPhase {
    Queued,
    Flying,
    Completed,
}

/// AppKit-native stand-in animation state for the park path (ADR-0044).
#[derive(Debug, Default)]
pub struct NativeAnim {
    flights: BTreeMap<WindowId, FlightState>,
    landing_queue: VecDeque<WindowId>,
    /// Claims written by `decide` and consumed by `began`. Decisions must not
    /// mutate (follow-owned windows are dropped before `began` and must never
    /// enter the flight state), so the claim is the hand-off.
    claims: BTreeMap<WindowId, (Rect, FlightIntent)>,
}

impl NativeAnim {
    /// Decide for one settled entry.
    ///
    /// The caller passes the route computed from live preview facts
    /// (ADR-0044 §1 containment predicate); this method reconciles it with
    /// any flight already in progress. `transition_from` is the live frame
    /// a fresh park-path begin covers first (ADR-0021).
    pub fn decide(
        &mut self,
        window_id: WindowId,
        transition_from: Option<Rect>,
        to: Rect,
        route: AnimationRoute,
    ) -> PresentationDecision {
        if let Some(flight) = self.flights.get(&window_id) {
            if flight.target == to && flight.phase == FlightPhase::Completed {
                // The stand-in already sits at the target. A hover flight
                // (retargeted while a third window blocked the container)
                // upgrades to a landing once the fresh route says the target
                // fits again; no AppKit work is needed for that.
                if flight.intent == FlightIntent::Hover
                    && route == AnimationRoute::StandInFlightWithLanding
                {
                    if let Some(flight) = self.flights.get_mut(&window_id) {
                        flight.intent = FlightIntent::Land;
                    }
                    self.landing_queue.push_back(window_id);
                }
                // Same target: the flight or the landing still owns this
                // window; nothing to do this pass.
                return PresentationDecision::Hold;
            }
            if flight.target == to && flight.phase != FlightPhase::Queued {
                // Same target mid-flight: nothing to do this pass.
                return PresentationDecision::Hold;
            }
            // Retarget (or re-issue a queued flight): the platform cancels
            // the old animation before starting the new one (ADR-0044 §2).
            // A landing queued by the previous episode is obsolete — the new
            // flight re-queues on completion.
            self.landing_queue.retain(|id| *id != window_id);
            self.claims.insert(window_id, (to, intent_for(route)));
            return PresentationDecision::Begin {
                from: flight.target,
                running: true,
            };
        }
        match route {
            AnimationRoute::DirectWrite => PresentationDecision::Write,
            AnimationRoute::ParkPath
            | AnimationRoute::StandInFlight
            | AnimationRoute::StandInFlightWithLanding => {
                self.claims.insert(window_id, (to, intent_for(route)));
                PresentationDecision::Begin {
                    from: transition_from.unwrap_or(to),
                    running: false,
                }
            }
        }
    }

    /// Consume claims into flights. Windows whose claim was superseded (the
    /// pass re-routed them elsewhere) drop the claim without starting one.
    pub fn began(&mut self, begins: &[PresentationBegin]) {
        for begin in begins {
            let Some((to, intent)) = self.claims.remove(&begin.window_id) else {
                continue;
            };
            if begin.to != to {
                continue;
            }
            // The episode's pre-animation frame survives a retarget, exactly
            // like the legacy timeline's redirect (ADR-0032).
            let origin = self
                .flights
                .get(&begin.window_id)
                .map_or(begin.from, |running| running.origin);
            self.flights.insert(
                begin.window_id,
                FlightState {
                    origin,
                    target: to,
                    intent,
                    phase: FlightPhase::Queued,
                },
            );
        }
    }

    /// Drain queued flights for the engine loop boundary to hand to the
    /// platform (cancel-then-animate happens there, outside the pass).
    pub fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        let mut pending = Vec::new();
        for (window_id, flight) in self.flights.iter_mut() {
            if flight.phase == FlightPhase::Queued {
                flight.phase = FlightPhase::Flying;
                pending.push(StandInFlight {
                    window_id: *window_id,
                    target: flight.target,
                });
            }
        }
        pending
    }

    /// A platform completion callback fired. Returns what the engine loop
    /// boundary must do with it (ADR-0044 §3: landings are queued, never
    /// written from the callback).
    pub fn notify_animation_completed(&mut self, window_id: WindowId) -> CompletionDisposition {
        let Some(flight) = self.flights.get_mut(&window_id) else {
            return CompletionDisposition::Unknown;
        };
        if flight.phase != FlightPhase::Flying {
            // A cancelled or already-completed flight: stale callback.
            return CompletionDisposition::Unknown;
        }
        flight.phase = FlightPhase::Completed;
        if flight.intent == FlightIntent::Land {
            self.landing_queue.push_back(window_id);
            return CompletionDisposition::Land;
        }
        CompletionDisposition::Hold
    }

    /// The engine loop boundary's landing outcome (ADR-0044 §4): a refused
    /// landing keeps the stand-in at the target and hands the window back to
    /// the passes. The flight drops so the next pass re-routes from live
    /// facts (the parked real window reads offscreen, so the settled pass
    /// writes it directly — the exact convergence the legacy timeline
    /// produced); the cover stays up until that write lands.
    pub fn notify_landing_outcome(&mut self, window_id: WindowId, landed: bool) {
        if !landed {
            self.flights.remove(&window_id);
            self.landing_queue.retain(|id| *id != window_id);
        } else {
            self.flights.remove(&window_id);
        }
    }

    /// Emit at most one landing per call: the engine loop boundary calls this
    /// every boundary, so landings serialize by completion order (ADR-0044
    /// §3: one window's landing write burst per boundary).
    pub fn advance(&mut self) -> Option<AnimationTick> {
        let window_id = self.landing_queue.pop_front()?;
        let target = self.flights.get(&window_id)?.target;
        // Unreachable today: every flight-removal path (abandon, interrupt,
        // take-over, landing outcome) also cleans the landing queue.
        debug_assert!(
            self.flights.contains_key(&window_id),
            "landing queued for a window without a flight: {window_id:?}"
        );
        Some(AnimationTick {
            window_id,
            rect: target,
            finished: true,
        })
    }

    pub fn animated_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.flights.keys().copied()
    }

    pub fn is_idle(&self) -> bool {
        self.flights.is_empty() && self.landing_queue.is_empty()
    }

    pub fn abandon(&mut self, window_id: WindowId) {
        self.flights.remove(&window_id);
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
    }

    pub fn abandon_all(&mut self) {
        self.flights.clear();
        self.landing_queue.clear();
        self.claims.clear();
    }

    /// Interrupt one flight: external facts (space switch, tiling off, window
    /// gone) won. The caller lands at the newest target or restores the
    /// episode's origin frame (ADR-0032).
    pub fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        let flight = self.flights.remove(&window_id)?;
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
        Some(TransitionInterruption {
            window_id,
            origin: flight.origin,
            target: flight.target,
        })
    }

    pub fn flight(&self, window_id: WindowId) -> Option<FlightState> {
        self.flights.get(&window_id).copied()
    }

    /// Whether a decide() claim awaits hand-over for this window.
    pub fn has_claim(&self, window_id: WindowId) -> bool {
        self.claims.contains_key(&window_id)
    }

    /// The target a decide() claim carries, if any. The composite host uses
    /// it to route a begin to the owner that claimed it — a claim whose
    /// target no longer matches the begin was left behind by an aborted
    /// pass (for example the park write failed after decide) and must not
    /// swallow the begin (the timeline never receives it then).
    pub fn claim_target(&self, window_id: WindowId) -> Option<Rect> {
        self.claims.get(&window_id).map(|(to, _)| *to)
    }

    /// Drop a stale claim without touching any flight. Called by the
    /// composite host when a begin's target mismatches the claim; the next
    /// pass re-decides from scratch.
    pub fn clear_claim(&mut self, window_id: WindowId) {
        self.claims.remove(&window_id);
    }

    /// Hand `window`'s flight to the pointer's follow clock (ticket 07): the
    /// flight leaves without landing and the caller gets the frame the
    /// window showed before the episode began.
    ///
    /// Known transient (review m3): the platform's AppKit tween keeps
    /// running until the follow clock's first per-tick present, whose
    /// instant frame write cancels it first (ADR-0044 §2 iron rule in
    /// `present`). The gesture's per-tick presents are the only clock from
    /// MouseDown on; the double motion lasts at most `duration_ms` and
    /// self-heals, and the take-over must not write windows from here
    /// (the state machine owns no writer).
    pub fn take_over_for_follow(&mut self, window_id: WindowId) -> Option<Rect> {
        let flight = self.flights.remove(&window_id)?;
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
        Some(flight.origin)
    }
}

fn intent_for(route: AnimationRoute) -> FlightIntent {
    match route {
        AnimationRoute::ParkPath | AnimationRoute::StandInFlightWithLanding => FlightIntent::Land,
        // A retarget whose fresh route says StandInFlight (the new target is
        // not accommodated yet) downgrades a Land flight to Hover on
        // purpose: the containment invariant (ADR-0044 §1) forbids landing
        // the real window while another window's live frame still overlaps
        // the target. The downgrade is not a stuck state: `decide` upgrades
        // a completed Hover flight the moment the fresh route says the
        // target fits again (no AppKit work needed for that).
        AnimationRoute::StandInFlight | AnimationRoute::DirectWrite => FlightIntent::Hover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_presentation::AnimationRoute;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn begin(window_id: WindowId, from: Rect, to: Rect) -> PresentationBegin {
        PresentationBegin {
            window_id,
            from,
            to,
        }
    }

    fn park_flight_to(window_id: WindowId, from: Rect, to: Rect) -> NativeAnim {
        let mut native = NativeAnim::default();
        native.decide(window_id, Some(from), to, AnimationRoute::ParkPath);
        native.began(&[begin(window_id, from, to)]);
        native
    }

    #[test]
    fn park_path_flight_queues_then_drains_then_completes_to_landing() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 300.0, 200.0);
        let mut native = park_flight_to(WindowId(1), from, to);

        // The queued flight drains exactly once, at the engine loop boundary.
        let pending = native.pending_stand_in_flights();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].window_id, WindowId(1));
        assert_eq!(pending[0].target, to);
        assert!(native.pending_stand_in_flights().is_empty());
        assert!(!native.is_idle());

        // The completion callback only registers the landing request.
        assert_eq!(
            native.notify_animation_completed(WindowId(1)),
            CompletionDisposition::Land
        );
        assert!(native.animated_windows().any(|id| id == WindowId(1)));

        // The landing is emitted serially, as a finished tick at the target.
        let tick = native.advance().expect("one landing per boundary");
        assert_eq!(tick.window_id, WindowId(1));
        assert_eq!(tick.rect, to);
        assert!(tick.finished);
        assert!(native.advance().is_none());

        // A successful landing retires the flight entirely.
        native.notify_landing_outcome(WindowId(1), true);
        assert!(native.is_idle());
    }

    #[test]
    fn same_target_pass_holds_while_flying_and_after_completion() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = park_flight_to(WindowId(2), from, to);
        let _ = native.pending_stand_in_flights();

        let decision = native.decide(WindowId(2), Some(from), to, AnimationRoute::ParkPath);
        assert_eq!(decision, PresentationDecision::Hold);

        let _ = native.notify_animation_completed(WindowId(2));
        let decision = native.decide(WindowId(2), Some(from), to, AnimationRoute::ParkPath);
        assert_eq!(decision, PresentationDecision::Hold);
    }

    #[test]
    fn different_target_retargets_from_the_current_flight_target() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let first = rect(200.0, 0.0, 100.0, 100.0);
        let second = rect(400.0, 0.0, 200.0, 100.0);
        let mut native = park_flight_to(WindowId(3), from, first);
        let _ = native.pending_stand_in_flights();

        let decision = native.decide(WindowId(3), Some(from), second, AnimationRoute::ParkPath);
        assert_eq!(
            decision,
            PresentationDecision::Begin {
                from: first,
                running: true,
            }
        );
        native.began(&[begin(WindowId(3), first, second)]);
        // The episode origin survives the retarget (ADR-0032 restore frame).
        let flight = native.flight(WindowId(3)).expect("flight");
        assert_eq!(flight.origin, from);
        assert_eq!(flight.target, second);
        // The queued replacement re-drains as a fresh flight.
        assert_eq!(native.pending_stand_in_flights().len(), 1);
    }

    #[test]
    fn refused_landing_drops_the_flight_and_the_next_pass_reroutes_fresh() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = park_flight_to(WindowId(4), from, to);
        let _ = native.pending_stand_in_flights();
        let _ = native.notify_animation_completed(WindowId(4));
        assert_eq!(
            native.advance().expect("landing request"),
            AnimationTick {
                window_id: WindowId(4),
                rect: to,
                finished: true,
            }
        );

        // The landing write is refused: the stand-in stays at the target and
        // the flight drops, so the next pass re-routes from live facts — the
        // parked real window reads offscreen and the settled pass writes it
        // directly (ADR-0044 §4, the legacy convergence).
        native.notify_landing_outcome(WindowId(4), false);
        assert!(native.flight(WindowId(4)).is_none());
        assert!(native.is_idle());
        let decision = native.decide(WindowId(4), Some(from), to, AnimationRoute::ParkPath);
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
        let mut native = park_flight_to(WindowId(5), from, first);
        let _ = native.pending_stand_in_flights();
        let _ = native.decide(WindowId(5), Some(from), second, AnimationRoute::ParkPath);
        native.began(&[begin(WindowId(5), first, second)]);

        let interruption = native.interrupt(WindowId(5)).expect("interruption");
        assert_eq!(interruption.origin, from);
        assert_eq!(interruption.target, second);
        assert!(native.is_idle());
        assert!(native.interrupt(WindowId(5)).is_none());
    }

    #[test]
    fn hover_flight_completes_without_a_landing_request() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = NativeAnim::default();
        native.decide(WindowId(6), Some(from), to, AnimationRoute::StandInFlight);
        native.began(&[begin(WindowId(6), from, to)]);
        let _ = native.pending_stand_in_flights();

        assert_eq!(
            native.notify_animation_completed(WindowId(6)),
            CompletionDisposition::Hold
        );
        assert!(native.advance().is_none());
        // The next pass re-routes from live facts; the same target holds.
        let decision = native.decide(WindowId(6), Some(from), to, AnimationRoute::StandInFlight);
        assert_eq!(decision, PresentationDecision::Hold);
    }

    #[test]
    fn stale_completion_callback_is_ignored() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = park_flight_to(WindowId(7), from, to);
        // Complete before the flight was ever drained: the platform cannot
        // have animated it, so the callback is stale.
        assert_eq!(
            native.notify_animation_completed(WindowId(7)),
            CompletionDisposition::Unknown
        );
        assert!(native.advance().is_none());
    }

    #[test]
    fn abandon_removes_flight_and_queued_landing() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = park_flight_to(WindowId(8), from, to);
        let _ = native.pending_stand_in_flights();
        let _ = native.notify_animation_completed(WindowId(8));

        native.abandon(WindowId(8));
        assert!(native.is_idle());
        assert!(native.advance().is_none());
    }

    #[test]
    fn direct_write_route_writes_without_touching_flight_state() {
        let mut native = NativeAnim::default();
        let decision = native.decide(
            WindowId(9),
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
        native.decide(WindowId(10), Some(from), to_a, AnimationRoute::ParkPath);
        native.decide(WindowId(11), Some(from), to_b, AnimationRoute::ParkPath);
        native.began(&[
            begin(WindowId(10), from, to_a),
            begin(WindowId(11), from, to_b),
        ]);
        let _ = native.pending_stand_in_flights();
        let _ = native.notify_animation_completed(WindowId(11));
        let _ = native.notify_animation_completed(WindowId(10));

        // Completion order, one landing per boundary (ADR-0044 §3).
        assert_eq!(native.advance().unwrap().window_id, WindowId(11));
        assert_eq!(native.advance().unwrap().window_id, WindowId(10));
        assert!(native.advance().is_none());
    }

    #[test]
    fn retarget_drops_the_stale_landing_request() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to_a = rect(200.0, 0.0, 100.0, 100.0);
        let to_b = rect(400.0, 0.0, 100.0, 100.0);
        let mut native = park_flight_to(WindowId(12), from, to_a);
        let _ = native.pending_stand_in_flights();
        assert_eq!(
            native.notify_animation_completed(WindowId(12)),
            CompletionDisposition::Land
        );

        // A pass retargets before the boundary drains the landing: the old
        // landing request is obsolete. Without the cleanup the next boundary
        // would land the real window at the newest target while the
        // retargeted flight has only just started (mid-flight landing).
        let decision = native.decide(WindowId(12), Some(from), to_b, AnimationRoute::ParkPath);
        assert!(matches!(decision, PresentationDecision::Begin { .. }));
        native.began(&[begin(WindowId(12), to_a, to_b)]);
        assert!(native.advance().is_none());

        // The new flight completes and lands once, at the newest target.
        let _ = native.pending_stand_in_flights();
        assert_eq!(
            native.notify_animation_completed(WindowId(12)),
            CompletionDisposition::Land
        );
        let tick = native.advance().expect("one landing for the new flight");
        assert_eq!(tick.window_id, WindowId(12));
        assert_eq!(tick.rect, to_b);
        assert!(native.advance().is_none());
    }

    #[test]
    fn completed_hover_lands_when_the_target_fits_again() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 0.0, 100.0, 100.0);
        let mut native = NativeAnim::default();
        // A stand-in-start flight whose target does not fit ends hover-only:
        // the stand-in carries the window at the target, no identity switch.
        native.decide(WindowId(13), None, to, AnimationRoute::StandInFlight);
        native.began(&[begin(WindowId(13), from, to)]);
        let _ = native.pending_stand_in_flights();
        assert_eq!(
            native.notify_animation_completed(WindowId(13)),
            CompletionDisposition::Hold
        );

        // While the container stays blocked, the completed flight holds.
        let decision = native.decide(WindowId(13), None, to, AnimationRoute::StandInFlight);
        assert!(matches!(decision, PresentationDecision::Hold));
        assert!(native.advance().is_none());

        // The blocking window moves away: the fresh route flips to
        // StandInFlightWithLanding and the completed hover upgrades to a
        // landing — no AppKit work, the stand-in already sits at the target.
        let decision = native.decide(
            WindowId(13),
            None,
            to,
            AnimationRoute::StandInFlightWithLanding,
        );
        assert!(matches!(decision, PresentationDecision::Hold));
        let tick = native.advance().expect("the upgrade queued the landing");
        assert_eq!(tick.window_id, WindowId(13));
        assert_eq!(tick.rect, to);
        assert!(tick.finished);
        native.notify_landing_outcome(WindowId(13), true);
        assert!(native.is_idle());
    }
}
