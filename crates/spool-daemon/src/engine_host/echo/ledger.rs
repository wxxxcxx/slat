use super::*;

/// What one geometry fact means for the suppression ledger it arrived in.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) enum EchoVerdict {
    /// The round's echo, absorbed without a Dirty Mark. `notice` carries the
    /// first-fact report payload; later facts of the same round fold into
    /// that line and arrive as `None`.
    Absorbed { notice: Option<EchoAbsorption> },
    /// The round's echo window, but the WindowServer frame contradicts the
    /// frame the write asked for. A real change; the round is retired.
    Mismatched {
        window: WindowId,
        generation: u64,
        expected: Rect,
        observed: Rect,
    },
    /// Not this ledger's echo: no entry, expired, or a fact kind the write
    /// did not expect. Any stale round is retired; the fact stays a real
    /// change.
    NotAnEcho,
}

/// The first absorbed fact of a round, with everything the diagnostic needs.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) struct EchoAbsorption {
    pub(in crate::engine_host) window: WindowId,
    pub(in crate::engine_host) generation: u64,
    pub(in crate::engine_host) evidence: &'static str,
    pub(in crate::engine_host) suppression_remaining: Duration,
}

/// Every layout geometry echo round in one place: the map, the write
/// generation counter, arming, judging, and expiry.
///
/// The ledger arms rounds from writes, judges facts against the frame the
/// write asked for, and retires expired rounds. It owns no ports: the caller
/// reads the WindowServer frame through [`EchoLedger::judge`]'s closure, and
/// the caller reports diagnostics from the verdict. The twin exemption
/// bookkeeping that gates the settled pass (`LayoutMemory::
/// arm_tween_exemption` in spool-domain, ADR-0006 rev 8) stays in the domain
/// crate: merging it here would drag engine orchestration into the domain
/// for no seam benefit.
pub(in crate::engine_host) struct EchoLedger {
    rounds: BTreeMap<WindowId, LayoutGeometryEcho>,
    /// Source of the write generation stamped on each echo round. It names the
    /// write whose echo a diagnostic compared, so a window written several
    /// times in one Loop stays traceable across rounds.
    next_generation: u64,
}

impl EchoLedger {
    pub(in crate::engine_host) fn new() -> Self {
        Self {
            rounds: BTreeMap::new(),
            next_generation: 0,
        }
    }

    fn next_write_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1);
        self.next_generation
    }

    /// Arm the echo rounds for one pass's real writes: one (window, asked
    /// frame) pair per written window, in report order. Callers that read a
    /// `LayoutPassReport` filter its `Written` rows; the landing drain hands
    /// the pairs its writes asked for directly.
    pub(in crate::engine_host) fn arm_pass_writes(
        &mut self,
        now: Instant,
        writes: &[(WindowId, spool_domain::FrameTransition)],
    ) {
        for (window_id, transition) in writes {
            let generation = self.next_write_generation();
            self.arm_round(now, *window_id, generation, *transition);
        }
    }

    /// Arm the round for one floating move: the floating write's own move and
    /// resize facts are suppressed against the frame it asked for.
    pub(in crate::engine_host) fn arm_floating_move(
        &mut self,
        now: Instant,
        window_id: WindowId,
        expected: Rect,
    ) {
        let generation = self.next_write_generation();
        self.rounds.insert(
            window_id,
            LayoutGeometryEcho::for_floating_move(now, window_id, generation, expected),
        );
    }

    /// Arm the round for one appeared-window write: the write's own move and
    /// resize facts are suppressed against the target it placed the window at.
    pub(in crate::engine_host) fn arm_appeared_window(
        &mut self,
        now: Instant,
        window_id: WindowId,
        from: Option<Rect>,
        to: Rect,
    ) {
        let generation = self.next_write_generation();
        self.arm_round(
            now,
            window_id,
            generation,
            spool_domain::FrameTransition {
                from,
                to,
                kind: spool_domain::TransitionKind::Instant,
            },
        );
    }

    /// Arm one round from a write. An animation-intent write (ticket 02,
    /// ADR-0044 §4) arms the tween exemption instead of the landing burst: the
    /// application tweens the frame over the measured bound, so expected facts
    /// are absorbed without frame judgment until the window expires. A write
    /// A write that changes neither origin nor size arms nothing, and the
    /// return value says so.
    pub(in crate::engine_host) fn arm_round(
        &mut self,
        now: Instant,
        window_id: WindowId,
        generation: u64,
        transition: spool_domain::FrameTransition,
    ) -> bool {
        let echo = if transition.kind == spool_domain::TransitionKind::Animated {
            LayoutGeometryEcho::for_tween_transition(now, window_id, generation, transition)
        } else {
            LayoutGeometryEcho::for_transition(now, window_id, generation, transition)
        };
        match echo {
            Some(echo) => {
                self.rounds.insert(window_id, echo);
                true
            }
            None => false,
        }
    }

    /// Arm a fully formed round as-is. Production arms rounds from writes;
    /// the tests use this to pin judge behavior for states the write verbs
    /// cannot reach, such as a round with no recorded expectation.
    #[cfg(test)]
    pub(in crate::engine_host) fn insert_round(&mut self, round: LayoutGeometryEcho) {
        self.rounds.insert(round.window, round);
    }

    /// Judge one geometry fact against the round armed for its window.
    ///
    /// `read_frame` is called at most once, and only when the round recorded
    /// an expectation and is not tween-exempt; it is how the caller hands the
    /// ledger the WindowServer's frame without the ledger owning a port.
    pub(in crate::engine_host) fn judge(
        &mut self,
        change: WindowFactChange,
        now: Instant,
        read_frame: impl FnOnce() -> Option<Rect>,
    ) -> EchoVerdict {
        let window_id = change.window_id();
        let armed = self
            .rounds
            .get(&window_id)
            .filter(|echo| now <= echo.suppress_until && echo.expects_fact(change))
            .copied();
        let Some(echo) = armed else {
            self.rounds.remove(&window_id);
            return EchoVerdict::NotAnEcho;
        };
        // A tween-exempt round (ticket 02, ADR-0044 §4) absorbs without frame
        // judgment, so the compositor read is skipped: the intermediate frame
        // carries no evidence the decision could use, and Fix A's cross-check
        // at expiry judges the settled frame instead.
        let observed = if echo.exempt_tween {
            None
        } else {
            echo.expected_frame.and_then(|_| read_frame())
        };
        match echo.decide(change, observed) {
            EchoDecision::Absorbed => {
                // The first absorbed fact of a suppression round carries the
                // report payload; later facts of the same round fold into
                // that line so one layout pass cannot flood the log.
                let notice = self.rounds.get_mut(&window_id).and_then(|echo| {
                    if echo.diagnosed {
                        return None;
                    }
                    echo.diagnosed = true;
                    let evidence = if echo.exempt_tween {
                        "tween-in-flight"
                    } else {
                        match (echo.expected_frame, observed) {
                            (Some(_), Some(_)) => "matched",
                            (Some(_), None) => "unreadable",
                            (None, _) => "expectation-missing",
                        }
                    };
                    Some(EchoAbsorption {
                        window: echo.window,
                        generation: echo.generation,
                        evidence,
                        suppression_remaining: echo.suppress_until.saturating_duration_since(now),
                    })
                });
                EchoVerdict::Absorbed { notice }
            }
            EchoDecision::Mismatched { expected, observed } => {
                match self.rounds.remove(&window_id) {
                    Some(echo) => EchoVerdict::Mismatched {
                        window: echo.window,
                        generation: echo.generation,
                        expected,
                        observed,
                    },
                    None => EchoVerdict::NotAnEcho,
                }
            }
            EchoDecision::NotAnEcho => {
                self.rounds.remove(&window_id);
                EchoVerdict::NotAnEcho
            }
        }
    }

    /// Drop one surface's armed round because that surface was retired.
    pub(in crate::engine_host) fn forget_surface(&mut self, window_id: WindowId) {
        self.rounds.remove(&window_id);
    }

    /// Retire the rounds whose suppression windows have expired.
    pub(in crate::engine_host) fn retain_expired(&mut self, now: Instant) {
        self.rounds.retain(|_, echo| now <= echo.suppress_until);
    }

    /// Read one round's state. Production reads rounds only through
    /// [`EchoLedger::judge`]; this keeps assertions off the map so the map can
    /// change shape without touching callers.
    #[cfg(test)]
    pub(in crate::engine_host) fn round_state(
        &self,
        window_id: WindowId,
    ) -> Option<&LayoutGeometryEcho> {
        self.rounds.get(&window_id)
    }

    /// Drop every round. Test isolation between scenarios; production
    /// retires rounds only by expiry or judgment.
    #[cfg(test)]
    pub(in crate::engine_host) fn clear(&mut self) {
        self.rounds.clear();
    }
}
