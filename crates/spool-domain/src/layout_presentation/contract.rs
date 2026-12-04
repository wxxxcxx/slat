use std::collections::BTreeSet;

use super::routing::PassFacts;
use crate::geometry::Rect;
use crate::ids::WindowId;
use crate::layout::LayoutEffect;
use crate::window::WindowLimits;

/// How one changed window of a settled pass is presented (the
/// [`LayoutPresentation`] contract's answer, ADR-0042).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PresentationDecision {
    /// Write through the real-window writer as before.
    Write,
    /// Write the same ordinary frame through the real-window writer, but
    /// with animation intent (ADR-0044 §1): the platform leaves the
    /// enhanced-UI no-animation guard off so the application tweens the
    /// frame over its measured bound, and the engine host arms the bounded
    /// reconciliation exemption around it (ADR-0044 §4) — geometry echoes
    /// inside the exemption window are absorbed, and the Fix A compositor
    /// cross-check is delayed until the window expires, then judged by the
    /// existing bounded retry. The write is still one ordinary write: the
    /// size→pos→size protocol is unchanged.
    WriteAnimated,
    /// The window animates toward this same target: leave it alone. Its
    /// landing happens when its animation finishes.
    Hold,
    /// Begin a new animation (`running: false`) or redirect the running one
    /// (`running: true`) toward the effect's frame.
    Begin { from: Rect, running: bool },
}

/// One window a settled pass handed over: covered, parked once, the park
/// write succeeded — the animation state takes it from `from` toward `to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresentationBegin {
    pub window_id: WindowId,
    pub from: Rect,
    pub to: Rect,
}

/// One frame an animation wants presented on a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationTick {
    pub window_id: WindowId,
    pub rect: Rect,
    /// The animation reached its target on this tick. It is over exactly
    /// once with this set, and the caller owns the two-phase landing and the
    /// stand-in withdrawal (ADR-0021 order).
    pub finished: bool,
}

/// One AppKit-native stand-in flight the presentation wants issued: the
/// stand-in flies from wherever it is to `target` in one animation
/// (ADR-0044 §3). The engine host issues it between the pass and the next
/// loop boundary — cancel first, then start the new animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInFlight {
    pub window_id: WindowId,
    pub target: Rect,
}

/// What a completed AppKit animation means for the window's identity
/// switch (ADR-0044 §3): the engine host serially emits the landings the
/// presentation queues, never more than one window's landing write burst
/// per loop boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionDisposition {
    /// The flight carried a landing intent: the endpoint switches identity.
    Land,
    /// The flight was a stand-in retarget with no landing intent: the
    /// stand-in stays.
    Hold,
    /// The window has no flight this presentation knows of.
    Unknown,
}

/// The pluggable layout presentation (ADR-0042): a settled pass hands its
/// diff to the strategy, the strategy answers one decision per changed
/// window and holds its own animation state. Two implementations remain —
/// [`InstantPresentation`] (the closed switch) and the daemon's composite
/// over [`crate::NativeAnim`] (the ADR-0044 dual path) — chosen once from
/// configuration at construction time.
pub trait LayoutPresentation {
    /// Answer one changed window's presentation decision for this pass.
    /// `limits` is the window's own size-limit fact (ADR-0044 §1's
    /// accommodation predicate, 2026-12-03 Amendment): the route consults
    /// whether the target can hold this window — never who occupies the
    /// target — so the decision needs no pass-wide frame set.
    /// `resident_proxy` is the persistent-static-stand-in identity the
    /// 2026-12-04 Amendment adds to that predicate's second question
    /// (当前是不是替身): `true` when the window's remembered effect is a
    /// resident Snapshot Proxy, the cover the ADR-0038 three-state
    /// evaluation keeps up while the real window parks offscreen. A
    /// resident proxy routes through the same four branches as an
    /// in-flight stand-in — never short-circuited to an instant write —
    /// with the accommodation judgment aimed at the container/proxy rect.
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
    ) -> PresentationDecision;

    /// Take over the windows the pass covered and parked (in pass order).
    /// Implementations without animation state do nothing.
    fn began(&mut self, begins: &[PresentationBegin]);

    /// Every animated window, ascending — the ResizeRequest suppression set.
    fn animated_windows(&self) -> BTreeSet<WindowId>;

    /// Whether nothing is animated: the engine loop skips its tick.
    fn is_idle(&self) -> bool;

    /// Advance the animation state by one engine boundary: the finished
    /// landings AppKit has marked done. There are no per-tick frames
    /// (ticket 04, ADR-0044 §3); a finished animation is over exactly once
    /// and no longer counts as animated afterwards.
    fn advance(&mut self, delta_ms: u32) -> Vec<AnimationTick>;

    /// Drop one window's animation without landing: external facts won and
    /// the reconcile convergence path takes over.
    fn abandon(&mut self, window_id: WindowId);

    /// Drop every animation without landing.
    fn abandon_all(&mut self);

    /// The AppKit-native flights queued but not yet issued (ADR-0044 §3):
    /// the engine host issues each between the pass and the next loop
    /// boundary — cancel the running animation first, then start the new
    /// one. Issued flights leave this queue; `notify_animation_completed`
    /// reports their end. Default: no native flights (the instant
    /// implementation never queues any).
    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        Vec::new()
    }

    /// An AppKit animation for `window_id` reached its target: the
    /// completion callback registered the fact (no engine work on the
    /// callback thread, ADR-0014); the engine loop boundary drains it here.
    /// Default: nothing is flying.
    fn notify_animation_completed(&mut self, _window_id: WindowId) -> CompletionDisposition {
        CompletionDisposition::Unknown
    }

    /// The engine host reports a landing write's outcome back: `true` for
    /// landed (the stand-in withdraws, the flight ends), `false` for refused
    /// (the flight drops too: the next pass re-routes from live facts, and
    /// the parked frame's offscreen read fails the on-screen gate, so the
    /// pass writes the real window directly).
    /// Default: nothing to report to.
    fn notify_landing_outcome(&mut self, _window_id: WindowId, _landed: bool) {}
}

/// The instant presentation: every changed window writes at once, and no
/// animation state exists to consult. Closing the switch constructs this
/// implementation, which names no animation machinery — a structural off,
/// not a downgrade (ADR-0042, decision 3).
#[derive(Debug, Clone, Copy, Default)]
pub struct InstantPresentation;

impl LayoutPresentation for InstantPresentation {
    fn decide(
        &mut self,
        _: WindowId,
        _: LayoutEffect,
        _: Option<Rect>,
        _: &PassFacts,
        _: WindowLimits,
        _: bool,
    ) -> PresentationDecision {
        PresentationDecision::Write
    }

    fn began(&mut self, _: &[PresentationBegin]) {}

    fn animated_windows(&self) -> BTreeSet<WindowId> {
        BTreeSet::new()
    }

    fn is_idle(&self) -> bool {
        true
    }

    fn advance(&mut self, _: u32) -> Vec<AnimationTick> {
        Vec::new()
    }

    fn abandon(&mut self, _: WindowId) {}

    fn abandon_all(&mut self) {}
}
