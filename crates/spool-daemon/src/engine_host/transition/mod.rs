//! The layout presentation strategy (ADR-0044): layout animation is dual-
//! path. Yielding windows (park path) fly their stand-ins with one AppKit
//! animation through [`NativeAnim`]; fitting windows (direct-write path)
//! take one ordinary write with animation intent and the system tweens the
//! frame (ADR-0044 §1/§4). Every entry routes through the same predicate —
//! target fits the window's live surroundings → direct write, otherwise →
//! stand-in flight — and `layoutTransitionAnimation = false` selects
//! [`spool_domain::InstantPresentation`], which names no animation state at
//! all (ADR-0042 decision 3). The legacy per-window tick timelines
//! (ADR-0041) were retired in ticket 04: no scheduler, no clock, no
//! per-tick presentation remains.

use std::collections::{BTreeMap, BTreeSet};

use spool_domain::{
    AnimationRoute, AnimationTick, CompletionDisposition, DiagnosticEvent, DiagnosticLevel,
    DisplayInfo, FrameTransition, InterruptibleLayoutPresentation, LayoutEffect, LayoutPassReport,
    LayoutPresentation, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus, NativeAnim,
    PassFacts, PresentationBegin, PresentationDecision, Rect, SpaceId, StandInFlight,
    TransitionInterruption, TransitionKind, WindowId, WindowWriting,
};

mod host;

pub(super) use super::{EngineDesktop, EngineHost};

/// The layout presentation (ADR-0044): yielding windows (the park path) fly
/// their stand-ins with one AppKit animation through [`NativeAnim`]; fitting
/// windows (the direct-write path) take one ordinary write with animation
/// intent (ADR-0044 §1/§4). The single state machine replaces the retired
/// legacy timelines (ticket 04).
pub(crate) struct CompositePresentation {
    native: NativeAnim,
    /// The `windowFrameAnimation` grant (ADR-0044 §5): the direct-write path
    /// may ask the system to tween. `false` makes every direct write instant
    /// too — the park path keeps flying (its gate is `layoutTransitionAnimation`).
    window_frame_animation: bool,
}

impl CompositePresentation {
    /// `window_frame_animation` is the `windowFrameAnimation` config value.
    /// The flight duration is not carried here: the engine host paces the
    /// AppKit stand-in animations itself (`layoutTransitionDurationMs`).
    pub(crate) fn new(window_frame_animation: bool) -> Self {
        Self {
            native: NativeAnim::default(),
            window_frame_animation,
        }
    }
}

impl LayoutPresentation for CompositePresentation {
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: spool_domain::LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        present: &spool_domain::PresentFrames,
    ) -> PresentationDecision {
        // Park and proxy effects have their own cover-first semantics; they
        // never fly. They write instantly: the geometry they stage is the
        // identity switch the animation machinery cannot see.
        let LayoutEffect::PlaceRealWindow(to) = effect else {
            return PresentationDecision::Write;
        };
        if self.native.flight(window_id).is_some() {
            // A flight owns this window: retarget/cancel is the flight's
            // business, whatever the current pass can see.
            let route = spool_domain::animation_route(
                spool_domain::AnimationStart::StandInFlight,
                to,
                present,
                window_id,
            );
            return self.native.decide(window_id, from, to, route);
        }
        // Every entry routes through the same dual-path predicate now
        // (ADR-0044 §1): animatable origins may begin, and the target's
        // fit decides the path. Non-animatable origins (Background and the
        // space-switch/startup tails) and off-screen legs write instantly.
        let may_begin = pass.origin.begins_layout_animation();
        let route = spool_domain::animation_route(
            spool_domain::AnimationStart::RealWindow,
            to,
            present,
            window_id,
        );
        let on_screen = |frame: Rect| spool_domain::frame_is_visible(frame, &[pass.screen_bounds]);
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
                    && self.window_frame_animation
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
                    self.native.decide(window_id, from, to, route)
                } else {
                    PresentationDecision::Write
                }
            }
        }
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

    fn animated_windows(&self) -> BTreeSet<WindowId> {
        self.native.animated_windows().collect()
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

    fn abandon(&mut self, window_id: WindowId) {
        self.native.abandon(window_id);
    }

    fn abandon_all(&mut self) {
        self.native.abandon_all();
    }

    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        self.native.pending_stand_in_flights()
    }

    fn notify_animation_completed(&mut self, window_id: WindowId) -> CompletionDisposition {
        self.native.notify_animation_completed(window_id)
    }

    fn notify_landing_outcome(&mut self, window_id: WindowId, landed: bool) {
        self.native.notify_landing_outcome(window_id, landed);
    }
}

impl InterruptibleLayoutPresentation for CompositePresentation {
    /// The one animation state machine answers every interruption.
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        self.native.interrupt(window_id)
    }
}
