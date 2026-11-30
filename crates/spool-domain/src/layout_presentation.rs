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

use std::collections::BTreeSet;

use crate::geometry::Rect;
use crate::ids::WindowId;
use crate::layout::LayoutEffect;

/// Which code path started a layout pass — fact data a strategy may key on,
/// never an animation permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    /// A command entry: swap, insert, ratio, Slot Profile.
    Command,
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
    /// noise); the command entries, Manual Reconcile, display reflow and the
    /// removal reflows (window closed/minimized/hidden, item #131) join.
    pub const fn begins_layout_animation(self) -> bool {
        matches!(
            self,
            Self::Command | Self::Reconcile | Self::DisplayReflow | Self::WindowGone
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

/// The pluggable layout presentation (ADR-0042): a settled pass hands its
/// diff to the strategy, the strategy answers one decision per changed
/// window and holds its own animation state. v1 has exactly two
/// implementations — [`InstantPresentation`] and the daemon's `TimelineAnim`
/// — chosen once from configuration at construction time.
pub trait LayoutPresentation {
    /// Answer one changed window's presentation decision for this pass.
    fn decide(
        &mut self,
        window_id: WindowId,
        effect: LayoutEffect,
        from: Option<Rect>,
        pass: &PassFacts,
    ) -> PresentationDecision;

    /// Take over the windows the pass covered and parked (in pass order).
    /// Implementations without animation state do nothing.
    fn began(&mut self, begins: &[PresentationBegin]);

    /// Every animated window, ascending — the ResizeRequest suppression set.
    fn animated_windows(&self) -> BTreeSet<WindowId>;

    /// Whether nothing is animated: the engine loop skips its tick.
    fn is_idle(&self) -> bool;

    /// Advance the animation clock by `delta_ms`: one answer per animated
    /// window, the rect its stand-in shows now. A finished animation is over
    /// exactly once and no longer counts as animated afterwards.
    fn advance(&mut self, delta_ms: u32) -> Vec<AnimationTick>;

    /// Drop one window's animation without landing: external facts won and
    /// the reconcile convergence path takes over.
    fn abandon(&mut self, window_id: WindowId);

    /// Drop every animation without landing.
    fn abandon_all(&mut self);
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
                        &pass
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
            instant.decide(WindowId(1), proxy, None, &command_pass(screen)),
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
        assert!(PassOrigin::Reconcile.begins_layout_animation());
        assert!(PassOrigin::DisplayReflow.begins_layout_animation());
        assert!(PassOrigin::WindowGone.begins_layout_animation());
        assert!(!PassOrigin::Background.begins_layout_animation());
    }
}
