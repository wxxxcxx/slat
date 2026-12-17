use super::types::{FlightIntent, FlightPhase, FlightState};
use crate::layout::LayoutEffect;
use crate::layout_presentation::{
    AnimationRoute, AnimationStart, CompletionDisposition, PassFacts, PresentationBegin,
    PresentationDecision, StandInFlight, animation_route,
};
use crate::restore::frame_is_visible;
use crate::{AnimationTick, LogicalWindowId, Rect, TransitionInterruption, WindowLimits};
use std::collections::{BTreeMap, VecDeque};

/// A `decide` hand-off awaiting `began`: the visible flight target, the
/// flight's endpoint intent, and whether the flight belongs to a resident
/// Snapshot Proxy (whose real window stays parked, ADR-0044 §3).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Claim {
    target: Rect,
    intent: FlightIntent,
    resident: bool,
}

/// AppKit-native stand-in animation state for the park path (ADR-0044).
#[derive(Debug, Default)]
pub struct NativeAnim {
    flights: BTreeMap<LogicalWindowId, FlightState>,
    landing_queue: VecDeque<LogicalWindowId>,
    /// Claims written by `decide` and consumed by `began`. Decisions must not
    /// mutate (follow-owned windows are dropped before `began` and must never
    /// enter the flight state), so the claim is the hand-off.
    claims: BTreeMap<LogicalWindowId, Claim>,
}

impl NativeAnim {
    /// The whole presentation decision for one changed window (ADR-0044
    /// §1's dual path): the pass gate (animatable origins, on-screen
    /// endpoints), the route through the accommodation predicate and the
    /// stand-in identity, and the flight reconciliation of
    /// [`NativeAnim::decide`].
    /// `window_frame_animation` is the config grant for the direct-write
    /// path; the park path keeps flying whatever it says. `resident_proxy`
    /// is the persistent-static-stand-in identity (ADR-0044 §1, 2026-12-04
    /// Amendment): a resident Snapshot Proxy starts from the same
    /// stand-in branches as an in-flight flight, with `limits` already
    /// aimed at the container/proxy rect by the caller (the settled
    /// adapter projects unknown minima through
    /// `persistent_stand_in_limits`). The one body the daemon's composite
    /// presentation and the decision-level tests both run.
    pub fn decide_for_pass(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        window_frame_animation: bool,
        resident_proxy: bool,
    ) -> PresentationDecision {
        // The ADR-0044 §1 four branches (2026-12-03 Amendment): the route
        // consults the accommodation predicate and the stand-in identity.
        // Stand-in identity is this state machine's own flight record or
        // the caller's resident-proxy fact — no other judgment exists.
        if let Some(flight) = self.flight(window_id) {
            // A flight owns this window: retarget/cancel is the flight's
            // business, whatever the current pass can see. The judged frame
            // is the effect's visible face (`flight_target`): a `SnapshotProxy`
            // effect mid-flight re-proxies the container, and flying toward
            // the effect's `frame()` (the offscreen park) would point the
            // stand-in offscreen. Every stand-in-start effect carries a face.
            let face = effect.flight_target().unwrap_or_else(|| effect.frame());
            let route = animation_route(AnimationStart::StandInFlight, face, limits);
            // A resident proxy's memory entry survives until its landing, so
            // `resident_proxy` stays true across retargets; the intent also
            // identifies a resident cover flight. Either fact keeps the
            // flight resident: its endpoint stays a cover target, never a
            // real-window landing while the container does not fit.
            let resident = resident_proxy || flight.intent == FlightIntent::Resident;
            return self.decide_claim(window_id, from, face, route, resident);
        }
        // ADR-0044 §1/§5: an effect with no visible face is a pure off-screen
        // leg (`ParkedRealWindow`). It never animates whatever the pass or the
        // origin asked for: its write is the instant park, and the visible
        // motion belongs to the target window's own timeline. This is the one
        // place the decision body says so, ahead of every branch below.
        if effect.flight_target().is_none() {
            return PresentationDecision::Write;
        }
        // A resident static stand-in (2026-12-04 Amendment) is a stand-in
        // start on par with an in-flight flight: it routes through the same
        // four branches with the same `AnimationStart::StandInFlight` — no
        // short-circuit ahead of the predicate. The entry gate applies to it
        // as a *new* flight (2026-12-05 adjudication, item #138 finding 5):
        // only an animatable origin may begin; `Background` writes instantly.
        // This deliberately diverges from the in-flight branch above, whose
        // retarget is origin-free — a running flight is held or redirected
        // whatever the entry, but a fresh one still needs the gate. The
        // accommodation target is the proxy rect
        // (the visible face); for the `SnapshotProxy` effect that is also
        // where the flight ends, and the real window's new offscreen park
        // stays instant (invisible — no animation to judge on screen).
        // A resident proxy whose fresh evaluation flipped to a fitting
        // real window takes the landing branch below and switches identity
        // at the size-matched endpoint.
        if resident_proxy {
            if let Some(face) = effect.flight_target() {
                // A resident proxy with no flight record is a fresh episode:
                // gate it like the real-window starts below.
                if !pass.origin.begins_layout_animation() {
                    return PresentationDecision::Write;
                }
                let route = animation_route(AnimationStart::StandInFlight, face, limits);
                return self.decide_claim(window_id, from, face, route, true);
            }
            // No visible face (`ParkedRealWindow`): the effect parks the
            // real window further offscreen — an instant write, the same
            // rule the ADR states for offscreen legs.
            return PresentationDecision::Write;
        }
        // Real-window starts. A `SnapshotProxy` evaluation for a window
        // with no remembered proxy is the park path's own cover-first
        // staging (`prepare_effect`): it writes instantly, the geometry it
        // stages is the identity switch the flight machinery only takes
        // over once the memory records the proxy (the next pass sees
        // `resident_proxy` and routes here). `PlaceRealWindow` routes
        // through the dual-path predicate; `ParkedRealWindow` is a pure
        // offscreen leg and writes instantly.
        let Some(to) = effect.place_real_window() else {
            return PresentationDecision::Write;
        };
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

    /// Decide for one settled entry (a real window start: no resident
    /// identity).
    ///
    /// The caller passes the route computed from the window's own size
    /// limits (ADR-0044 §1 accommodation predicate, 2026-12-03 Amendment);
    /// this method reconciles it with any flight already in progress.
    /// `transition_from` is the live frame a fresh park-path begin covers
    /// first (ADR-0021).
    pub fn decide(
        &mut self,
        window_id: LogicalWindowId,
        transition_from: Option<Rect>,
        to: Rect,
        route: AnimationRoute,
    ) -> PresentationDecision {
        self.decide_claim(window_id, transition_from, to, route, false)
    }

    /// [`Self::decide`] with the persistent-static-stand-in identity folded
    /// in (ADR-0044 §1, 2026-12-04 Amendment). A resident cover flight
    /// re-derives its endpoint intent from the fresh route on every pass: an
    /// unaccommodated StandInFlight is a cover-only [`FlightIntent::Resident`]
    /// (the real window stays parked, it does not land on a container that
    /// cannot hold it); an accommodated StandInFlightWithLanding upgrades to
    /// the identity switch, [`FlightIntent::Land`]. The non-resident rule is
    /// unchanged: a flight that was going to land keeps landing at the newest
    /// target even when the retarget route is StandInFlight (ticket 04's
    /// slot-drag commit redirect).
    fn decide_claim(
        &mut self,
        window_id: LogicalWindowId,
        transition_from: Option<Rect>,
        to: Rect,
        route: AnimationRoute,
        resident: bool,
    ) -> PresentationDecision {
        if let Some(flight) = self.flights.get(&window_id) {
            if flight.target == to && flight.phase == FlightPhase::Completed {
                // The stand-in already sits at the target. A hover or
                // resident-cover flight (retargeted while a third window
                // blocked the container) upgrades to a landing once the fresh
                // route says the target fits again; no AppKit work is needed
                // for that.
                if matches!(flight.intent, FlightIntent::Hover | FlightIntent::Resident)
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
            let intent = if resident {
                resident_intent_for(route)
            } else if flight.intent == FlightIntent::Land {
                FlightIntent::Land
            } else {
                intent_for(route)
            };
            self.landing_queue.retain(|id| *id != window_id);
            self.claims.insert(
                window_id,
                Claim {
                    target: to,
                    intent,
                    resident,
                },
            );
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
                let intent = if resident {
                    resident_intent_for(route)
                } else {
                    intent_for(route)
                };
                self.claims.insert(
                    window_id,
                    Claim {
                        target: to,
                        intent,
                        resident,
                    },
                );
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
            let Some(claim) = self.claims.remove(&begin.window_id) else {
                continue;
            };
            if begin.to != claim.target {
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
                    target: claim.target,
                    intent: claim.intent,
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
                    from: flight.origin,
                    target: flight.target,
                });
            }
        }
        pending
    }

    /// A platform completion callback fired. Returns what the engine loop
    /// boundary must do with it (ADR-0044 §3: landings are queued, never
    /// written from the callback).
    pub fn notify_animation_completed(
        &mut self,
        window_id: LogicalWindowId,
    ) -> CompletionDisposition {
        let Some(flight) = self.flights.get_mut(&window_id) else {
            return CompletionDisposition::Unknown;
        };
        if flight.phase != FlightPhase::Flying {
            // A cancelled or already-completed flight: stale callback.
            return CompletionDisposition::Unknown;
        }
        flight.phase = FlightPhase::Completed;
        let intent = flight.intent;
        match intent {
            FlightIntent::Land => {
                self.landing_queue.push_back(window_id);
                CompletionDisposition::Land
            }
            FlightIntent::Resident => {
                // A resident cover-only flight ends when the cover reaches
                // its proxy rect: the real window already sits at its
                // offscreen park and there is no identity switch. Retire the
                // flight so the window leaves `animated_windows()` and rect
                // convergence / ResizeRequest parking resume (review
                // finding 4).
                self.flights.remove(&window_id);
                CompletionDisposition::Hold
            }
            FlightIntent::Hover => CompletionDisposition::Hold,
        }
    }

    /// The engine loop boundary's landing outcome (ADR-0044 §4): a refused
    /// landing keeps the stand-in at the target and hands the window back to
    /// the passes. The flight drops so the next pass re-routes from live
    /// facts (the parked real window reads offscreen, so the settled pass
    /// writes it directly — the exact convergence the legacy timeline
    /// produced); the cover stays up until that write lands.
    pub fn notify_landing_outcome(&mut self, window_id: LogicalWindowId, landed: bool) {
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

    pub fn animated_windows(&self) -> impl Iterator<Item = LogicalWindowId> + '_ {
        self.flights.keys().copied()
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

    /// Interrupt one flight: external facts (space switch, tiling off, window
    /// gone) won. The caller lands at the newest target or restores the
    /// episode's origin frame (ADR-0032).
    pub fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        let flight = self.flights.remove(&window_id)?;
        self.landing_queue.retain(|id| *id != window_id);
        self.claims.remove(&window_id);
        Some(TransitionInterruption {
            window_id,
            origin: flight.origin,
            target: flight.target,
            // A resident cover-only flight's target is the visible proxy
            // rect, never the real window's landing frame: the real window
            // already sits at its offscreen park and stays there (ADR-0044
            // §3 two-frame separation). Every other flight lands at its
            // visible endpoint, as before.
            landing: (flight.intent != FlightIntent::Resident).then_some(flight.target),
        })
    }

    pub fn flight(&self, window_id: LogicalWindowId) -> Option<FlightState> {
        self.flights.get(&window_id).copied()
    }

    /// Whether a decide() claim awaits hand-over for this window.
    pub fn has_claim(&self, window_id: LogicalWindowId) -> bool {
        self.claims.contains_key(&window_id)
    }

    /// The target a decide() claim carries, if any. The composite host uses
    /// it to route a begin to the owner that claimed it — a claim whose
    /// target no longer matches the begin was left behind by an aborted
    /// pass (for example the park write failed after decide) and must not
    /// swallow the begin (the timeline never receives it then).
    pub fn claim_target(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.claims.get(&window_id).map(|claim| claim.target)
    }

    /// Drop a stale claim without touching any flight. Called by the
    /// composite host when a begin's target mismatches the claim; the next
    /// pass re-decides from scratch.
    pub fn clear_claim(&mut self, window_id: LogicalWindowId) {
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

/// The endpoint intent of a resident Snapshot Proxy's flight: the visible
/// motion is always the cover's, so an unaccommodated target is a cover-only
/// `Resident` flight (the real window stays parked), and only an
/// accommodated target switches identity (`Land`).
fn resident_intent_for(route: AnimationRoute) -> FlightIntent {
    match route {
        AnimationRoute::StandInFlight => FlightIntent::Resident,
        AnimationRoute::ParkPath | AnimationRoute::StandInFlightWithLanding => FlightIntent::Land,
        AnimationRoute::DirectWrite => FlightIntent::Hover,
    }
}
