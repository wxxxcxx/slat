//! The layout presentation strategy (ADR-0042): one decision point answers,
//! per changed window of a settled pass, how that window is presented —
//! written at once, held for a running animation, or handed to a new one.
//!
//! The contract lives in domain as pure values (ADR-0011); the animation
//! state lives with the daemon implementation. The chosen implementation is
//! evaluated once from configuration at construction time; call sites only
//! report where a pass came from ([`PassOrigin`]), never whether animation
//! is wanted. The visual presentation specs (`crate::presentation`) are a
//! separate concern.

use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::Rect;
use crate::ids::WindowId;
use crate::layout::LayoutEffect;

/// Which code path started a layout pass — fact data a strategy may key on,
/// never an animation permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    /// A command entry: insert, ratio, Slot Profile.
    Command,
    /// A keyboard swap or container swap (alt+shift+h/j/k/l and friends):
    /// the ADR-0044 tracer entry. Its yielding windows fly their stand-ins
    /// with one AppKit-native animation (the park path); every other entry
    /// routes through the same dual path (ADR-0044 §1).
    Swap,
    /// A reconcile pass the user asked for explicitly (Manual Reconcile):
    /// its corrections are layout changes like any command's, so the settled
    /// strategy animates the changed visible-Space windows (spec Q5).
    Reconcile,
    /// A display topology change reflowing the surviving displays' visible
    /// Spaces. Parked rescues and restore placements stay instant: they are
    /// first/last-state placements with no moving cover.
    DisplayReflow,
    /// A tile left the layout — the window was closed, minimized or hidden
    /// (per-window `WindowVanished`/`WindowMinimized`, or the App-level
    /// `ApplicationHidden`/`ApplicationTerminated`) and the pass reflows the
    /// survivors into the freed space. Only the survivors animate: the
    /// leaving window's own convergence (cover dismissal, unbind) is exactly
    /// the pre-animation path.
    WindowGone,
    /// The Split Handle MouseUp commit (ADR-0044 §6): the gesture updated
    /// only ratios, the handle overlay and the Focus Backdrop while live, so
    /// the release pass is the first layout write of the whole episode and
    /// takes the ADR-0044 §1 dual path — yielding windows park-fly, fitting
    /// windows direct-write with the system tween.
    SplitHandleRelease,
    /// Every other caller: startup adoption, event-driven reconcile (moves,
    /// resizes, activations — the event-storm noise the spec's instant
    /// semantics guard), rule moves, space-switch tails, layer toggles.
    Background,
}

impl PassOrigin {
    /// Whether a settled pass from this origin may begin a new layout
    /// animation. A running animation is still held or redirected whatever
    /// the origin; this only decides whether a window with no animation yet
    /// starts one. Event-driven move/resize reconcile writes instantly
    /// (spec entry matrix: an event storm must never produce animation
    /// noise); the command entries, Manual Reconcile, display reflow, the
    /// removal reflows (window closed/minimized/hidden, item #131) and the
    /// Split Handle release commit (ADR-0044 §6) join.
    pub const fn begins_layout_animation(self) -> bool {
        matches!(
            self,
            Self::Command
                | Self::Swap
                | Self::Reconcile
                | Self::DisplayReflow
                | Self::WindowGone
                | Self::SplitHandleRelease
        )
    }
}

/// The per-pass facts a presentation decision may consult and the park path
/// shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassFacts {
    pub origin: PassOrigin,
    /// The visible frame this pass lays out into: the on-screen test's
    /// bounds.
    pub screen_bounds: Rect,
    /// Where parked windows wait offscreen.
    pub offscreen_corner: crate::OffscreenCorner,
}

/// The frames of the real windows still present on screen during one layout
/// pass (ADR-0044 §1). Sourced from the pass's own diff: the live frames of
/// the entries whose effect keeps the real window visible. A window parked
/// offscreen, or leaving the screen entirely, holds no frame that can
/// collide.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PresentFrames {
    frames: BTreeMap<WindowId, Rect>,
}

impl FromIterator<(WindowId, Rect)> for PresentFrames {
    fn from_iter<I: IntoIterator<Item = (WindowId, Rect)>>(frames: I) -> Self {
        Self {
            frames: frames.into_iter().collect(),
        }
    }
}

impl PresentFrames {
    /// The ADR-0044 §1 containment check: can the target container hold the
    /// real window right now? It can when the target frame intersects no
    /// other still-present window's current frame — the operating reading of
    /// "放不下": the target region is occupied, or the container is smaller
    /// than the window. The window's own current frame never blocks it
    /// (a resize or move in place starts from itself); touching edges do
    /// not overlap (`Rect::intersects` is half-open).
    ///
    /// Deliberate narrowing (ticket 01): only the occupancy half is
    /// mechanical today, and `PresentFrames` carries only the changed
    /// `PlaceRealWindow` entries at their live frames — unchanged tiling
    /// windows and floating windows are invisible here. Safe because the
    /// engine never lays out two windows overlapping, and floating windows
    /// layer above the tiling grid; a fuller reading (container size,
    /// unchanged-window occupancy) lands with the later tickets that widen
    /// the rerouted entries.
    pub fn accommodates(&self, target: Rect, except: WindowId) -> bool {
        self.frames
            .iter()
            .all(|(id, frame)| *id == except || !frame.intersects(target))
    }
}

/// Where an animation would start from (ADR-0044 §1's two rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationStart {
    /// The real window is on screen at the effect's `from` frame.
    RealWindow,
    /// The real window is parked and a stand-in already carries the motion;
    /// the flight retargets from wherever the stand-in is now.
    StandInFlight,
}

/// Which of the ADR-0044 §1 four branches one changed window takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationRoute {
    /// Real start, accommodated: one ordinary write; the system tweens it
    /// (the direct-write path).
    DirectWrite,
    /// Real start, not accommodated: stand-in covers first, the real window
    /// parks, the stand-in carries the motion and lands at the endpoint.
    ParkPath,
    /// Stand-in start, not accommodated: the stand-in flies to the target
    /// and stays stand-in — no identity switch while the target is occupied.
    StandInFlight,
    /// Stand-in start, accommodated: the stand-in flies and the endpoint
    /// switches identity (the two-phase landing) once the size matches.
    StandInFlightWithLanding,
}

/// Route one changed window through the ADR-0044 §1 four branches. Pure:
/// the caller gathers the present frames from the pass's own diff.
pub fn animation_route(
    start: AnimationStart,
    target: Rect,
    present: &PresentFrames,
    window_id: WindowId,
) -> AnimationRoute {
    let accommodated = present.accommodates(target, window_id);
    match (start, accommodated) {
        (AnimationStart::RealWindow, true) => AnimationRoute::DirectWrite,
        (AnimationStart::RealWindow, false) => AnimationRoute::ParkPath,
        (AnimationStart::StandInFlight, false) => AnimationRoute::StandInFlight,
        (AnimationStart::StandInFlight, true) => AnimationRoute::StandInFlightWithLanding,
    }
}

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
/// over [`NativeAnim`] (the ADR-0044 dual path) — chosen once from
/// configuration at construction time.
pub trait LayoutPresentation {
    /// Answer one changed window's presentation decision for this pass.
    /// `present` carries the still-present real-window frames the pass read
    /// (ADR-0044 §1): the containment check consults them, so the decision
    /// never needs engine plumbing beyond the pass's own diff.
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
        present: &PresentFrames,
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
        _: &PresentFrames,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn command_pass(screen: Rect) -> PassFacts {
        PassFacts {
            origin: PassOrigin::Command,
            screen_bounds: screen,
            offscreen_corner: crate::OffscreenCorner::BottomRight,
        }
    }

    /// The instant presentation writes every changed window, whatever the
    /// pass origin and whatever the target — deciding anything else is not
    /// its business.
    #[test]
    fn the_instant_presentation_writes_every_changed_window() {
        let mut instant = InstantPresentation;
        let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let targets = [
            Rect::new(100.0, 0.0, 100.0, 100.0),
            Rect::new(5000.0, 0.0, 100.0, 100.0),
        ];
        for origin in [
            PassOrigin::Command,
            PassOrigin::Reconcile,
            PassOrigin::DisplayReflow,
            PassOrigin::Background,
        ] {
            for to in targets {
                let pass = PassFacts {
                    origin,
                    ..command_pass(screen)
                };
                assert_eq!(
                    instant.decide(
                        WindowId(1),
                        LayoutEffect::PlaceRealWindow(to),
                        Some(screen),
                        &pass,
                        &PresentFrames::default(),
                    ),
                    PresentationDecision::Write
                );
            }
        }
        // A park or proxy effect is its own presentation state; the instant
        // presentation writes it like anything else.
        let proxy = LayoutEffect::SnapshotProxy {
            proxy_rect: screen,
            offscreen_rect: screen,
            target_aspect_ratio: 1.0,
            best_capture_size: screen.size,
        };
        assert_eq!(
            instant.decide(
                WindowId(1),
                proxy,
                None,
                &command_pass(screen),
                &PresentFrames::default(),
            ),
            PresentationDecision::Write
        );
    }

    /// The instant presentation has no animation state to report, advance,
    /// or abandon.
    #[test]
    fn the_instant_presentation_has_no_animation_state() {
        let mut instant = InstantPresentation;
        assert!(instant.is_idle());
        assert!(instant.animated_windows().is_empty());
        assert!(instant.advance(200).is_empty());
        instant.began(&[PresentationBegin {
            window_id: WindowId(1),
            from: Rect::new(0.0, 0.0, 100.0, 100.0),
            to: Rect::new(200.0, 0.0, 100.0, 100.0),
        }]);
        instant.abandon(WindowId(1));
        instant.abandon_all();
        assert!(instant.is_idle(), "nothing was ever animated");
    }

    /// The origin policy (ticket 05, item #131): the command entries, Manual
    /// Reconcile, display reflow and removal reflows may begin a new layout
    /// animation; the event-driven move/resize reconcile, startup, rule moves
    /// and space-switch tails keep the instant semantics of the spec's entry
    /// matrix.
    #[test]
    fn only_animatable_origins_begin_animations() {
        assert!(PassOrigin::Command.begins_layout_animation());
        assert!(PassOrigin::Swap.begins_layout_animation());
        assert!(PassOrigin::Reconcile.begins_layout_animation());
        assert!(PassOrigin::DisplayReflow.begins_layout_animation());
        assert!(PassOrigin::WindowGone.begins_layout_animation());
        assert!(!PassOrigin::Background.begins_layout_animation());
    }

    fn present(frames: &[(WindowId, Rect)]) -> PresentFrames {
        frames.iter().copied().collect()
    }

    /// ADR-0044 §1: a target is accommodated when no other still-present
    /// window's current frame intersects it. The window's own frame never
    /// blocks it, and touching edges do not overlap.
    #[test]
    fn containment_ignores_the_window_itself_and_touching_edges() {
        let a = Rect::new(0.0, 0.0, 400.0, 300.0);
        let b = Rect::new(400.0, 0.0, 400.0, 300.0);
        let frames = present(&[(WindowId(1), a), (WindowId(2), b)]);
        // Window 1 grows to exactly window 2's left edge: accommodated.
        assert!(frames.accommodates(Rect::new(0.0, 0.0, 400.0, 300.0), WindowId(1)));
        // Window 1 grows one pixel into window 2: not accommodated.
        assert!(!frames.accommodates(Rect::new(0.0, 0.0, 401.0, 300.0), WindowId(1)));
        // A window with no frames present at all is always accommodated.
        assert!(PresentFrames::default().accommodates(a, WindowId(1)));
    }

    /// The four branches (ADR-0044 §1): a swap target is occupied → park
    /// path; a survivor's vacated region is free → direct write; a stand-in
    /// retarget stays stand-in while occupied, and lands once free.
    #[test]
    fn routing_follows_the_four_branches() {
        let a = Rect::new(0.0, 0.0, 400.0, 300.0);
        let b = Rect::new(400.0, 0.0, 400.0, 300.0);
        let frames = present(&[(WindowId(1), a), (WindowId(2), b)]);

        // Swap: window 1's target is window 2's current frame → park path.
        assert_eq!(
            animation_route(AnimationStart::RealWindow, b, &frames, WindowId(1)),
            AnimationRoute::ParkPath
        );
        // Survivor refill: window 3 moves into window 1's vacated region
        // once window 1 leaves the screen (no longer present) → direct
        // write.
        let vacated = present(&[(WindowId(2), b)]);
        assert_eq!(
            animation_route(AnimationStart::RealWindow, a, &vacated, WindowId(3)),
            AnimationRoute::DirectWrite
        );
        // Stand-in retarget while the target region is occupied: the
        // identity switch waits — no landing.
        assert_eq!(
            animation_route(AnimationStart::StandInFlight, b, &frames, WindowId(1)),
            AnimationRoute::StandInFlight
        );
        // Stand-in retarget once the region is free: the endpoint switches
        // identity.
        assert_eq!(
            animation_route(AnimationStart::StandInFlight, a, &vacated, WindowId(1)),
            AnimationRoute::StandInFlightWithLanding
        );
    }

    /// A parked real window reads back at its offscreen anchor, so it never
    /// blocks an on-screen target: present frames carry whatever the pass
    /// saw, and the caller gathers them from the diff (visible entries
    /// only).
    #[test]
    fn parked_windows_do_not_block_on_screen_targets() {
        let parked = Rect::new(-2000.0, -2000.0, 400.0, 300.0);
        let frames = present(&[(WindowId(1), parked)]);
        assert!(frames.accommodates(Rect::new(0.0, 0.0, 400.0, 300.0), WindowId(2)));
    }
}
