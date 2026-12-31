use super::types::{FlightIntent, FlightPhase, FlightState};
use crate::legacy::layout::LayoutEffect;
use crate::legacy::layout_presentation::{
    AnimationRoute, CompletionDisposition, LandingRequest, LayoutChangeKind, PassFacts,
    PresentationBegin, PresentationDecision, SpaceVisibility, StandInFlight, animation_route,
};
use crate::legacy::presentation::FrameAnimationSpec;
use crate::legacy::restore::frame_is_visible;
use crate::legacy::{LogicalWindowId, Rect, TransitionInterruption, WindowLimits};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

/// A `decide` hand-off awaiting `began`: the visible flight target and the
/// flight's endpoint intent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Claim {
    target: Rect,
    intent: FlightIntent,
}

/// AppKit-native stand-in animation state.
#[derive(Debug, Default)]
pub struct NativeAnim {
    flights: BTreeMap<LogicalWindowId, FlightState>,
    landing_queue: VecDeque<LogicalWindowId>,
    /// Claims written by `decide` and consumed by `began`.
    claims: BTreeMap<LogicalWindowId, Claim>,
}

impl NativeAnim {
    /// The whole presentation decision for one changed window.
    ///
    /// Every animatable discrete geometry change goes through the stand-in
    /// flight. The endpoint intent is decided by the accommodation predicate:
    /// a target that holds the window's own limits lands the real window
    /// (`FlightIntent::Land`), one that does not stays a resident stand-in
    /// (`FlightIntent::Resident`).
    #[allow(clippy::too_many_arguments)]
    pub fn decide_for_pass(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
        change_kind: LayoutChangeKind,
    ) -> PresentationDecision {
        if let Some(_flight) = self.flight(window_id) {
            let face = effect.flight_target().unwrap_or_else(|| effect.frame());
            let route = animation_route(face, limits);
            return self.decide_claim(window_id, from, face, route);
        }
        // An effect with no visible face is a pure off-screen leg
        // (`ParkedRealWindow`): its write is the instant park.
        let Some(face) = effect.flight_target() else {
            return PresentationDecision::Write;
        };
        // Only visible Spaces animate; invisible background Spaces share the
        // exact same pipeline and skip stand-in flights at this single gate.
        if pass.space_visibility != SpaceVisibility::Visible {
            return PresentationDecision::Write;
        }
        // Drift corrections (target slot unchanged) write directly so system
        // EUI handles the transition without creating a stand-in.
        if change_kind == LayoutChangeKind::DriftCorrection {
            return PresentationDecision::Write;
        }
        let on_screen = |frame: Rect| frame_is_visible(frame, &[pass.screen_bounds]);
        // A fresh real-window start needs both ends on screen: an off-screen
        // leg is an instant park/restore, never a flight. A resident proxy's
        // real window is already parked offscreen, so only its visible proxy
        // face is judged.
        if !resident_proxy && !from.is_some_and(on_screen) {
            return PresentationDecision::Write;
        }
        if !on_screen(face) {
            return PresentationDecision::Write;
        }
        let route = animation_route(face, limits);
        self.decide_claim(window_id, from.or(Some(face)), face, route)
    }

    /// Decide for one settled entry (a real window start: no resident
    /// identity). Callers pass the route computed from the window's size
    /// limits; this method reconciles it with any flight already in progress.
    pub fn decide(
        &mut self,
        window_id: LogicalWindowId,
        transition_from: Option<Rect>,
        to: Rect,
        route: AnimationRoute,
    ) -> PresentationDecision {
        self.decide_claim(window_id, transition_from, to, route)
    }

    fn decide_claim(
        &mut self,
        window_id: LogicalWindowId,
        transition_from: Option<Rect>,
        to: Rect,
        route: AnimationRoute,
    ) -> PresentationDecision {
        if let Some(flight) = self.flights.get(&window_id) {
            let desired = intent_for(route);
            if flight.target == to && flight.phase == FlightPhase::Completed {
                // The stand-in already sits at the target. A resident flight
                // upgrades to a landing once the target fits again; a landed
                // flight downgrades when the newest target no longer does.
                if flight.intent != desired {
                    if let Some(flight) = self.flights.get_mut(&window_id) {
                        flight.intent = desired;
                    }
                    if desired == FlightIntent::Land {
                        self.landing_queue.push_back(window_id);
                    }
                }
                return PresentationDecision::Hold;
            }
            if flight.target == to && flight.phase != FlightPhase::Queued {
                return PresentationDecision::Hold;
            }
            self.landing_queue.retain(|id| *id != window_id);
            self.claims.insert(
                window_id,
                Claim {
                    target: to,
                    intent: desired,
                },
            );
            return PresentationDecision::Begin {
                from: flight.target,
                running: true,
            };
        }
        self.claims.insert(
            window_id,
            Claim {
                target: to,
                intent: intent_for(route),
            },
        );
        PresentationDecision::Begin {
            from: transition_from.unwrap_or(to),
            running: false,
        }
    }

    /// Consume claims into flights. Windows whose claim was superseded or
    /// belongs to an aborted pass drop the stale claim without starting one.
    pub fn began(&mut self, begins: &[PresentationBegin]) {
        for begin in begins {
            let Some(claim) = self.claims.remove(&begin.window_id) else {
                continue;
            };
            if begin.to != claim.target {
                continue;
            }
            let (origin, start, last_written) = match self.flights.get(&begin.window_id) {
                Some(running) => (running.origin, running.start, running.last_written),
                None => (begin.from, None, begin.from),
            };
            self.flights.insert(
                begin.window_id,
                FlightState {
                    origin,
                    target: claim.target,
                    intent: claim.intent,
                    phase: FlightPhase::Queued,
                    opacity: None,
                    start,
                    segment_from: begin.from,
                    last_written,
                },
            );
        }
    }

    /// Enqueue one cover flight directly (Maximize/Monocle cover path):
    /// drop any pending landing and claim for the window, then start a fresh
    /// queued flight from `from` to `target` with the given endpoint intent.
    pub fn begin_cover_flight(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
    ) {
        self.begin_cover_flight_with_opacity(window_id, from, target, intent, None);
    }

    pub fn begin_cover_flight_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
        opacity: Option<(f64, f64)>,
    ) {
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
        let (start, last_written) = match self.flights.get(&window_id) {
            Some(running) => (running.start, running.last_written),
            None => (None, from),
        };
        self.flights.insert(
            window_id,
            FlightState {
                origin: from,
                target,
                intent,
                phase: FlightPhase::Queued,
                opacity,
                start,
                segment_from: from,
                last_written,
            },
        );
    }

    /// Drain queued flights for the engine loop boundary to hand to the
    /// platform.
    pub fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        let mut pending = Vec::new();
        for (window_id, flight) in self.flights.iter_mut() {
            if flight.phase == FlightPhase::Queued {
                flight.phase = FlightPhase::Flying;
                pending.push(StandInFlight {
                    window_id: *window_id,
                    from: flight.origin,
                    target: flight.target,
                    opacity: flight.opacity,
                });
            }
        }
        pending
    }

    /// A platform completion callback fired. Returns what the engine loop
    /// boundary must do with it.
    pub fn notify_animation_completed(
        &mut self,
        window_id: LogicalWindowId,
    ) -> CompletionDisposition {
        let Some(flight) = self.flights.get_mut(&window_id) else {
            return CompletionDisposition::Unknown;
        };
        if flight.phase != FlightPhase::Flying {
            return CompletionDisposition::Unknown;
        }
        flight.phase = FlightPhase::Completed;
        flight.start = None;
        match flight.intent {
            FlightIntent::Land | FlightIntent::ReleaseProxy => {
                self.landing_queue.push_back(window_id);
                CompletionDisposition::Land
            }
            FlightIntent::Resident => {
                // The resident cover sits on its endpoint and the real window
                // stays parked. Retire the flight so rect convergence and
                // ResizeRequest parking resume.
                self.flights.remove(&window_id);
                CompletionDisposition::Resident
            }
            FlightIntent::DismissParked => {
                // The pushed-out sibling cover left the screen; dismiss it
                // while the real window remains parked offscreen.
                self.flights.remove(&window_id);
                CompletionDisposition::Dismissed
            }
        }
    }

    /// The engine loop boundary's landing outcome.
    pub fn notify_landing_outcome(&mut self, window_id: LogicalWindowId, landed: bool) {
        if !landed {
            self.flights.remove(&window_id);
            self.landing_queue.retain(|id| *id != window_id);
        } else {
            self.flights.remove(&window_id);
        }
    }

    /// Emit at most one landing per call.
    pub fn next_landing(&mut self) -> Option<LandingRequest> {
        let window_id = self.landing_queue.pop_front()?;
        let target = self.flights.get(&window_id)?.target;
        debug_assert!(
            self.flights.contains_key(&window_id),
            "landing queued for a window without a flight: {window_id:?}"
        );
        Some(LandingRequest {
            window_id,
            rect: target,
        })
    }

    pub fn record_flight_takeoff(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        to: Rect,
        start: Instant,
    ) -> bool {
        if let Some(flight) = self.flights.get_mut(&window_id) {
            let first_takeoff = flight.start.is_none();
            flight.target = to;
            flight.phase = FlightPhase::Flying;
            flight.start = Some(start);
            flight.segment_from = from;
            flight.last_written = from;
            return first_takeoff;
        }
        // Direct standalone timeline start (used by unit tests that start a
        // stand-in timeline without a prior layout-pass `began`).
        self.flights.insert(
            window_id,
            FlightState {
                origin: from,
                target: to,
                intent: FlightIntent::Land,
                phase: FlightPhase::Flying,
                opacity: None,
                start: Some(start),
                segment_from: from,
                last_written: from,
            },
        );
        true
    }

    pub fn flight_last_written(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.flights
            .get(&window_id)
            .filter(|flight| flight.start.is_some())
            .map(|flight| flight.last_written)
    }

    pub fn due_stand_in_flights(
        &self,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> Vec<(LogicalWindowId, Rect)> {
        self.flights
            .iter()
            .filter_map(|(&window_id, flight)| {
                let start = flight.start?;
                let elapsed = now.saturating_duration_since(start);
                spec.finished(elapsed).then_some((window_id, flight.target))
            })
            .collect()
    }

    /// The interpolated visible frame and optional opacity for one active
    /// flight at `now`, using the engine's easing and interpolation math.
    /// Returns `None` when the window has no active flight.
    pub fn flight_sample_at(
        &self,
        window_id: LogicalWindowId,
        spec: &FrameAnimationSpec,
        now: Instant,
    ) -> Option<(Rect, Option<f64>)> {
        let flight = self.flights.get(&window_id)?;
        let start = flight.start?;
        let elapsed = now.saturating_duration_since(start);
        let progress = if spec.duration.is_zero() {
            1.0
        } else {
            (elapsed.as_secs_f64() / spec.duration.as_secs_f64()).clamp(0.0, 1.0)
        };
        let eased = crate::legacy::presentation::ease_standin_flight(progress);
        let frame = crate::legacy::presentation::interpolate_frame(
            flight.segment_from,
            flight.target,
            eased,
        );
        let opacity = flight
            .opacity
            .map(|(from, to)| crate::legacy::presentation::interpolate_opacity(from, to, eased));
        Some((frame, opacity))
    }

    pub fn has_active_stand_in_flight(&self, window_id: LogicalWindowId) -> bool {
        self.flights
            .get(&window_id)
            .is_some_and(|flight| flight.start.is_some())
    }

    pub fn active_stand_in_flights(&self) -> Vec<LogicalWindowId> {
        self.flights
            .iter()
            .filter(|(_, flight)| flight.start.is_some())
            .map(|(&window_id, _)| window_id)
            .collect()
    }

    pub fn record_flight_landed_frame(&mut self, window_id: LogicalWindowId, frame: Rect) {
        if let Some(flight) = self.flights.get_mut(&window_id) {
            flight.last_written = frame;
        }
    }

    pub fn clear_flight_timeline(&mut self, window_id: LogicalWindowId) -> bool {
        let Some(flight) = self.flights.get_mut(&window_id) else {
            return false;
        };
        flight.start.take().is_some()
    }

    pub fn animated_windows(&self) -> impl Iterator<Item = LogicalWindowId> + '_ {
        self.flights.keys().copied()
    }

    pub fn release_proxy_windows(&self) -> impl Iterator<Item = LogicalWindowId> + '_ {
        self.flights
            .iter()
            .filter(|(_, flight)| flight.intent == FlightIntent::ReleaseProxy)
            .map(|(window_id, _)| *window_id)
    }

    pub fn is_idle(&self) -> bool {
        self.flights.is_empty() && self.landing_queue.is_empty()
    }

    pub fn abandon(&mut self, window_id: LogicalWindowId) {
        self.flights.remove(&window_id);
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
    }

    pub fn abandon_all(&mut self) {
        self.flights.clear();
        self.landing_queue.clear();
        self.claims.clear();
    }

    /// Interrupt one flight: external facts won.
    pub fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        let flight = self.flights.remove(&window_id)?;
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
        Some(TransitionInterruption {
            window_id,
            origin: flight.origin,
            target: flight.target,
            landing: matches!(
                flight.intent,
                FlightIntent::Land | FlightIntent::ReleaseProxy
            )
            .then_some(flight.target),
        })
    }

    pub fn flight(&self, window_id: LogicalWindowId) -> Option<FlightState> {
        self.flights.get(&window_id).copied()
    }

    pub fn has_claim(&self, window_id: LogicalWindowId) -> bool {
        self.claims.contains_key(&window_id)
    }

    pub fn claim_target(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.claims.get(&window_id).map(|claim| claim.target)
    }

    pub fn clear_claim(&mut self, window_id: LogicalWindowId) {
        self.claims.remove(&window_id);
    }
}

fn intent_for(route: AnimationRoute) -> FlightIntent {
    match route {
        AnimationRoute::StandInFlightWithLanding => FlightIntent::Land,
        AnimationRoute::StandInFlight => FlightIntent::Resident,
    }
}
