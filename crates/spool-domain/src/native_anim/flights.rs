use super::types::{FlightIntent, FlightPhase, FlightState};
use crate::layout::LayoutEffect;
use crate::layout_presentation::{
    AnimationRoute, AnimationStart, CompletionDisposition, PassFacts, PresentationBegin,
    PresentationDecision, StandInFlight, animation_route,
};
use crate::restore::frame_is_visible;
use crate::{AnimationTick, Rect, TransitionInterruption, WindowId, WindowLimits};
use std::collections::{BTreeMap, VecDeque};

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
    /// The whole presentation decision for one changed window (ADR-0044
    /// §1's dual path): the pass gate (animatable origins, on-screen
    /// endpoints), the route through the accommodation predicate and the
    /// stand-in identity, and the flight reconciliation of
    /// [`NativeAnim::decide`].
    /// `window_frame_animation` is the config grant for the direct-write
    /// path; the park path keeps flying whatever it says. The one body the
    /// daemon's composite presentation and the decision-level tests both run.
    pub fn decide_for_pass(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        window_frame_animation: bool,
    ) -> PresentationDecision {
        // Park and proxy effects have their own cover-first semantics (`prepare_effect`);
        // they never fly. They write instantly: the geometry they stage is the
        // identity switch the animation machinery cannot see.
        let LayoutEffect::PlaceRealWindow(to) = effect else {
            return PresentationDecision::Write;
        };
        // The ADR-0044 §1 four branches (2026-12-03 Amendment): the route
        // consults the accommodation predicate and the stand-in identity.
        // Stand-in identity is this state machine's own flight record — the
        // same stand-in/proxy identity machinery the park path stages; no
        // second judgment exists.
        if self.flight(window_id).is_some() {
            // A flight owns this window: retarget/cancel is the flight's
            // business, whatever the current pass can see.
            let route = animation_route(AnimationStart::StandInFlight, to, limits);
            return self.decide(window_id, from, to, route);
        }
        // Every entry routes through the same dual-path predicate now
        // (ADR-0044 §1): animatable origins may begin, and the target's
        // fit decides the path. Non-animatable origins (Background and the
        // space-switch/startup tails) and off-screen legs write instantly.
        let may_begin = pass.origin.begins_layout_animation();
        let route = animation_route(AnimationStart::RealWindow, to, limits);
        let on_screen = |frame: Rect| frame_is_visible(frame, &[pass.screen_bounds]);
        match route {
            // Direct-write path (ADR-0044 §1): the target fits the window's
            // live surroundings — survivor refills (WindowGone), the Split
            // Handle release commit's fitting windows (ticket 03), and every
            // other entry whose target is free. One ordinary write with
            // animation intent, no stand-in, no park. An off-screen leg
            // stays instant (the park-path gate's rule applied to the same
            // ends).
            AnimationRoute::DirectWrite => {
                if may_begin
                    && window_frame_animation
                    && from.is_some_and(on_screen)
                    && on_screen(to)
                {
                    PresentationDecision::WriteAnimated
                } else {
                    PresentationDecision::Write
                }
            }
            // Park-path begins gate exactly like the direct-write gate:
            // animatable origins only, and on-screen frames both ends.
            // Everything else writes instantly.
            _ => {
                if may_begin && from.is_some_and(on_screen) && on_screen(to) {
                    self.decide(window_id, from, to, route)
                } else {
                    PresentationDecision::Write
                }
            }
        }
    }

    /// Decide for one settled entry.
    ///
    /// The caller passes the route computed from the window's own size
    /// limits (ADR-0044 §1 accommodation predicate, 2026-12-03 Amendment);
    /// this method reconciles it with any flight already in progress.
    /// `transition_from` is the live frame a fresh park-path begin covers
    /// first (ADR-0021).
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
            // flight re-queues on completion. The landing intent belongs to
            // the episode, not the hop: a flight that was going to land
            // keeps landing at the newest target even when the retarget
            // route itself is a follow-shaped StandInFlight (ticket 04's
            // slot-drag commit redirect).
            let intent = if flight.intent == FlightIntent::Land {
                FlightIntent::Land
            } else {
                intent_for(route)
            };
            self.landing_queue.retain(|id| *id != window_id);
            self.claims.insert(window_id, (to, intent));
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
}

fn intent_for(route: AnimationRoute) -> FlightIntent {
    match route {
        AnimationRoute::ParkPath | AnimationRoute::StandInFlightWithLanding => FlightIntent::Land,
        // A retarget whose fresh route says StandInFlight (the new target
        // cannot hold the window) downgrades a Land flight to Hover on
        // purpose: the ADR-0044 §1 accommodation invariant forbids the
        // endpoint identity switch while the target violates the window's
        // known size limits. The downgrade is not a stuck state: `decide`
        // upgrades a completed Hover flight the moment the fresh route says
        // the target fits again (no AppKit work needed for that).
        AnimationRoute::StandInFlight | AnimationRoute::DirectWrite => FlightIntent::Hover,
    }
}
