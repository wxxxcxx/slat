use std::collections::BTreeSet;
use std::time::Instant;

use super::routing::{LayoutChangeKind, PassFacts};
use crate::legacy::layout::LayoutEffect;
use crate::legacy::native_anim::{FlightIntent, FlightState};
use crate::legacy::presentation::FrameAnimationSpec;
use crate::legacy::window::WindowLimits;
use crate::legacy::{LogicalWindowId, Rect};

/// How one changed window of a settled pass is presented (the
/// [`LayoutPresentation`] contract's answer, ADR-0042).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PresentationDecision {
    /// Write through the real-window writer as before.
    Write,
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
    pub window_id: LogicalWindowId,
    pub from: Rect,
    pub to: Rect,
}

/// One finished stand-in flight ready to land its real window at the loop
/// boundary (ADR-0044 §3: at most one landing write burst per loop boundary).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandingRequest {
    pub window_id: LogicalWindowId,
    pub rect: Rect,
}

/// One stand-in frame timeline the presentation wants started: the stand-in's
/// frame travels from `from` (the episode's pre-animation frame) to `target`
/// on the engine's own timeline (ADR-0046 as amended by Item #155). The
/// engine host starts it between the pass and the next loop boundary, and
/// from then on writes one interpolated frame per tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInFlight {
    pub window_id: LogicalWindowId,
    pub from: Rect,
    pub target: Rect,
    /// Optional `(start_alpha, end_alpha)` fade synchronized with the flight
    /// (`Some((1.0, 0.0))` for push-out, `Some((0.0, 1.0))` for pull-back).
    pub opacity: Option<(f64, f64)>,
}

/// What a completed AppKit animation means for the window's identity
/// switch (ADR-0044 §3): the engine host serially emits the landings the
/// presentation queues, never more than one window's landing write burst
/// per loop boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionDisposition {
    /// The flight carried a landing intent: the endpoint switches identity.
    Land,
    /// A resident stand-in reached its endpoint: it stays resident at the
    /// target, the real window stays parked.
    Resident,
    /// A pushed-out sibling cover left the screen: dismiss the cover while the
    /// real window stays parked offscreen.
    Dismissed,
    /// The window has no flight this presentation knows of.
    Unknown,
}

/// The pluggable layout presentation (ADR-0042): a settled pass hands its
/// diff to the strategy, the strategy answers one decision per changed
/// window and holds its own animation state. Two implementations remain —
/// [`InstantPresentation`] (the closed switch) and the daemon's composite
/// over [`crate::legacy::NativeAnim`] (the ADR-0044 dual path) — chosen once from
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
    #[allow(clippy::too_many_arguments)]
    fn decide(
        &mut self,
        window_id: LogicalWindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        limits: WindowLimits,
        resident_proxy: bool,
        change_kind: LayoutChangeKind,
    ) -> PresentationDecision;

    /// Take over the windows the pass covered and parked (in pass order).
    /// Implementations without animation state do nothing.
    fn began(&mut self, begins: &[PresentationBegin]);

    /// Every animated window, ascending — the ResizeRequest suppression set.
    fn animated_windows(&self) -> BTreeSet<LogicalWindowId>;

    /// Windows whose active flight is releasing a parked proxy back to a real
    /// floating or un-tiled window (must survive tiling-off and stand-in
    /// retention until landed).
    fn release_proxy_windows(&self) -> BTreeSet<LogicalWindowId> {
        BTreeSet::new()
    }

    /// Whether nothing is animated: the engine loop skips its tick.
    fn is_idle(&self) -> bool;

    /// Drain at most one queued landing request per loop boundary (ADR-0044 §3).
    fn next_landing(&mut self) -> Option<LandingRequest>;

    /// Drop one window's animation without landing: external facts won and
    /// the reconcile convergence path takes over.
    fn abandon(&mut self, window_id: LogicalWindowId);

    /// Drop every animation without landing.
    fn abandon_all(&mut self);

    /// Enqueue a cover flight directly from a Maximize/Monocle layout pass:
    /// the cover travels `from` → `target` and its endpoint switches identity
    /// (`Land`) or stays resident (`Resident`). Default: no animation state.
    fn begin_cover_flight(
        &mut self,
        _window_id: LogicalWindowId,
        _from: Rect,
        _target: Rect,
        _intent: FlightIntent,
    ) {
    }

    fn begin_cover_flight_with_opacity(
        &mut self,
        window_id: LogicalWindowId,
        from: Rect,
        target: Rect,
        intent: FlightIntent,
        _opacity: Option<(f64, f64)>,
    ) {
        self.begin_cover_flight(window_id, from, target, intent);
    }

    /// The stand-in frame timelines queued but not yet started: the engine
    /// host starts each between the pass and the next loop boundary, on the
    /// same `now` and spec as the real windows' timelines. Started flights
    /// leave this queue; `notify_animation_completed` reports their end.
    /// Default: no stand-in flights (the instant implementation never queues
    /// any).
    fn pending_stand_in_flights(&mut self) -> Vec<StandInFlight> {
        Vec::new()
    }

    /// A stand-in frame timeline for `window_id` reached its target: the
    /// engine's frame animator reports it at the tick that lands the frame,
    /// and the loop boundary converts it into the queued landing.
    /// Default: nothing is flying.
    fn notify_animation_completed(&mut self, _window_id: LogicalWindowId) -> CompletionDisposition {
        CompletionDisposition::Unknown
    }

    /// The engine host reports a landing write's outcome back: `true` for
    /// landed (the stand-in withdraws, the flight ends), `false` for refused
    /// (the flight drops too: the next pass re-routes from live facts, and
    /// the parked frame's offscreen read fails the on-screen gate, so the
    /// pass writes the real window directly).
    /// Default: nothing to report to.
    fn notify_landing_outcome(&mut self, _window_id: LogicalWindowId, _landed: bool) {}

    /// Record takeoff of one AppKit stand-in animation on the single flight
    /// table. Returns `true` when this is the flight's first takeoff (not a
    /// mid-flight retarget).
    fn record_flight_takeoff(
        &mut self,
        _window_id: LogicalWindowId,
        _from: Rect,
        _to: Rect,
        _start: Instant,
    ) -> bool {
        false
    }

    /// Last frame written to the stand-in while in flight (fallback origin on
    /// retarget when the platform frame is unreadable).
    fn flight_last_written(&self, _window_id: LogicalWindowId) -> Option<Rect> {
        None
    }

    /// Read one window's current flight state (for inspection and tests).
    fn flight_state(&self, _window_id: LogicalWindowId) -> Option<FlightState> {
        None
    }

    /// Every active stand-in flight whose AppKit animation deadline has
    /// elapsed at `now`, returning `(window_id, target)`.
    fn due_stand_in_flights(
        &self,
        _spec: &FrameAnimationSpec,
        _now: Instant,
    ) -> Vec<(LogicalWindowId, Rect)> {
        Vec::new()
    }

    /// The interpolated stand-in frame and optional opacity at `now` for an
    /// active flight. Default: no timeline.
    fn stand_in_sample_at(
        &self,
        _window_id: LogicalWindowId,
        _spec: &FrameAnimationSpec,
        _now: Instant,
    ) -> Option<(Rect, Option<f64>)> {
        None
    }

    /// Whether `window_id` currently owns an active stand-in timeline.
    fn has_active_stand_in_flight(&self, _window_id: LogicalWindowId) -> bool {
        false
    }

    /// All windows with an active stand-in timeline (`start.is_some()`).
    fn active_stand_in_flights(&self) -> Vec<LogicalWindowId> {
        Vec::new()
    }

    /// Record that the stand-in's exact target frame was written at deadline.
    fn record_flight_landed_frame(&mut self, _window_id: LogicalWindowId, _frame: Rect) {}

    /// Clear the active stand-in timeline (`start = None`) without removing
    /// the flight's interruption/landing state. Returns `true` if a timeline
    /// was active.
    fn clear_flight_timeline(&mut self, _window_id: LogicalWindowId) -> bool {
        false
    }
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
        _: LogicalWindowId,
        _: LayoutEffect,
        _: Option<Rect>,
        _: &PassFacts,
        _: WindowLimits,
        _: bool,
        _: LayoutChangeKind,
    ) -> PresentationDecision {
        PresentationDecision::Write
    }

    fn began(&mut self, _: &[PresentationBegin]) {}

    fn animated_windows(&self) -> BTreeSet<LogicalWindowId> {
        BTreeSet::new()
    }

    fn is_idle(&self) -> bool {
        true
    }

    fn next_landing(&mut self) -> Option<LandingRequest> {
        None
    }

    fn abandon(&mut self, _: LogicalWindowId) {}

    fn abandon_all(&mut self) {}
}
