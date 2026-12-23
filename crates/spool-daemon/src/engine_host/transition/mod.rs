//! The layout presentation strategy (ADR-0044): layout animation is dual-
//! path. Yielding windows (park path) fly their stand-ins with one AppKit
//! animation through [`NativeAnim`]; fitting windows (direct-write path)
//! take one ordinary write with animation intent, which hands the window to
//! the engine's frame timeline (ADR-0046). Every entry routes through the same predicate —
//! the target holds the window's own size limits → direct write, otherwise
//! → stand-in flight (the 2026-12-03 Amendment, item #138; accommodation,
//! not occupancy) — and `layoutTransitionAnimation = false` selects
//! [`spool_domain::InstantPresentation`], which names no animation state at
//! all (ADR-0042 decision 3). The legacy per-window tick timelines
//! (ADR-0041) were retired in ticket 04: no scheduler, no clock, no
//! per-tick presentation remains.

use std::collections::{BTreeMap, BTreeSet};

use spool_domain::{
    AnimationTick, CompletionDisposition, DiagnosticEvent, DiagnosticLevel, DisplayInfo,
    FlightIntent, FrameTransition, InterruptibleLayoutPresentation, LayoutChangeKind, LayoutEffect,
    LayoutPassReport, LayoutPresentation, LayoutWindowStatus, LogicalWindowId, NativeAnim,
    PassFacts, PresentationBegin, PresentationDecision, Rect, SpaceId, StandInFlight,
    TransitionInterruption, TransitionKind, WindowLimits, WindowWriting, WriteIntent,
};

mod host;
mod proxy_release;

pub(super) use super::{EngineDesktop, EngineHost};

/// The layout presentation (ADR-0044): yielding windows (the park path) fly
/// their stand-ins with one AppKit animation through [`NativeAnim`]; fitting
/// windows (the direct-write path) take one ordinary write with animation
/// intent (ADR-0044 §1/§4). The single state machine replaces the retired
/// legacy timelines (ticket 04).
pub(crate) struct CompositePresentation {
    native: NativeAnim,
}

impl CompositePresentation {
    /// The flight duration is not carried here: the engine host paces the
    /// stand-in animations itself (`layoutTransitionDurationMs`).
    pub(crate) fn new() -> Self {
        Self {
            native: NativeAnim::default(),
        }
    }
}

impl LayoutPresentation for CompositePresentation {
    fn decide(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
        change_kind: LayoutChangeKind,
    ) -> PresentationDecision {
        self.native.decide_for_pass(
            window_id,
            effect,
            from,
            pass,
            limits,
            resident_proxy,
            change_kind,
        )
    }

    /// Route each hand-over to the owner that claimed it in `decide`. A
    /// native claim whose target no longer matches the begin was left
    /// behind by an aborted pass (for example the park write failed after
    /// decide) — handing it to `native.began` would drop the begin (review
    /// m4), so the stale claim is cleared and the next pass re-decides from
    /// scratch.
    fn began(&mut self, begins: &[PresentationBegin]) {
        let mut live_begins = Vec::new();
        for begin in begins {
            if self.native.has_claim(begin.window_id)
                && self.native.claim_target(begin.window_id) != Some(begin.to)
            {
                self.native.clear_claim(begin.window_id);
                continue;
            }
            live_begins.push(*begin);
        }
        if !live_begins.is_empty() {
            self.native.began(&live_begins);
        }
    }

    fn animated_windows(&self) -> BTreeSet<LogicalWindowId> {
        self.native.animated_windows().collect()
    }

    fn release_proxy_windows(&self) -> BTreeSet<LogicalWindowId> {
        self.native.release_proxy_windows().collect()
    }

    fn is_idle(&self) -> bool {
        self.native.is_idle()
    }

    fn advance(&mut self, _delta_ms: u32) -> Vec<AnimationTick> {
        // The landing request is due work (ADR-0044 §3: one landing per
        // loop boundary). No per-tick frames exist anymore: AppKit drives
        // the flight frames (ticket 04).
        self.native.advance().into_iter().collect()
    }

    fn abandon(&mut self, window_id: LogicalWindowId) {
        self.native.abandon(window_id);
    }

    fn abandon_all(&mut self) {
        self.native.abandon_all();
    }

    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        self.native.pending_stand_in_flights()
    }

    fn begin_cover_flight(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
    ) {
        self.native
            .begin_cover_flight(window_id, from, target, intent);
    }

    fn begin_cover_flight_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
        opacity: Option<(f64, f64)>,
    ) {
        self.native
            .begin_cover_flight_with_opacity(window_id, from, target, intent, opacity);
    }

    fn notify_animation_completed(&mut self, window_id: LogicalWindowId) -> CompletionDisposition {
        self.native.notify_animation_completed(window_id)
    }

    fn notify_landing_outcome(&mut self, window_id: LogicalWindowId, landed: bool) {
        self.native.notify_landing_outcome(window_id, landed);
    }
}

impl InterruptibleLayoutPresentation for CompositePresentation {
    /// The one animation state machine answers every interruption.
    fn interrupt(&mut self, window_id: LogicalWindowId) -> Option<TransitionInterruption> {
        self.native.interrupt(window_id)
    }
}
