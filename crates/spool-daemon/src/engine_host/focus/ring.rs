//! The focus ring's edge bookkeeping: when one ring is owed, and for which
//! window.
//!
//! The platform presenter owns the drawing (a transient `CAShapeLayer` fade on
//! the Space's Overlay panel, ticket 03 of the focus-truth-monocle spec). This
//! module owns the decision, so it stays a deterministic fact:
//!
//! - the system reported a focus *event* — the focused window, or `None`;
//! - the event names a window different from the previous focus event, so an
//!   internal click that refocuses the same window does not replay a ring;
//! - the window is managed (tiling or floating), and the surface it is
//!   presented on — the stand-in covering it, else its live WindowServer
//!   frame — can be read;
//! - `focusRing.enabled` is on.
//!
//! A Space switch landing replays the same judgement once against the live
//! focus fact, because focus usually follows the Space without a new system
//! event. The judgement is also gated by `desktop_io_enabled` and by tiling
//! being effectively on: a paused engine owns no panel to draw on.

use super::*;
use spool_domain::FocusRingPresentationSpec;

/// The daemon's focus-ring state: the resolved spec and the Space the engine
/// last presented.
///
/// The focus trace itself lives in [`super::FocusGuard`], because it is the
/// daemon's durable focus fact and not a ring detail. The ring only judges an
/// event against the one before it.
pub(in crate::engine_host) struct FocusRingEdge {
    spec: Option<FocusRingPresentationSpec>,
    /// The Space the engine last presented. `None` means it never presented
    /// one; a change is the Space switch landing that owes one replay against
    /// live focus.
    last_space: Option<Option<SpaceId>>,
}

impl FocusRingEdge {
    pub(in crate::engine_host) fn new(spec: Option<FocusRingPresentationSpec>) -> Self {
        Self {
            spec,
            last_space: None,
        }
    }

    pub(in crate::engine_host) fn spec(&self) -> Option<&FocusRingPresentationSpec> {
        self.spec.as_ref()
    }

    /// Judge one focus event. `Some(window)` means "play a ring for this
    /// window", already filtered by the enabled switch and the dedup edge.
    ///
    /// The predicate is intentionally independent of management: an unmanaged
    /// window still becomes the previous event, so a later focus *back* onto a
    /// managed window plays even though the unmanaged window drew nothing.
    pub(in crate::engine_host) fn observe_event(
        &self,
        previous: Option<Option<LogicalWindowId>>,
        focused: Option<LogicalWindowId>,
    ) -> Option<LogicalWindowId> {
        let window = focused?;
        if previous == Some(focused) {
            return None;
        }
        self.spec.as_ref()?;
        Some(window)
    }

    /// Record the engine's current Space and report whether it changed since
    /// the previous tick. The first observation is not a landing: the daemon's
    /// startup presents the Space it was already on.
    pub(in crate::engine_host) fn observe_space(&mut self, space: Option<SpaceId>) -> bool {
        let previous = self.last_space.replace(space);
        matches!(previous, Some(previous) if previous != space)
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Judge one system focus event and, if it names a managed window with
    /// a readable presented surface, play one ring for it.
    pub(in crate::engine_host) fn on_focus_changed(&mut self, focused: Option<WindowId>) {
        let focused = focused.map(|surface| self.resolve_surface_unowned(surface));
        let previous = self.focus_guard.note_focus_event(focused);
        // The cluster's colour matrix follows focus: the stand-in that gains
        // focus turns coloured, the one that loses it greys out (or hides when
        // the pointer is elsewhere). Re-present every cover before the ring's
        // early returns so a focus event that plays no ring still recolours.
        self.refresh_standin_control_visibility();
        // Maximize follows the same trace and runs on the event, before the
        // reconcile: focusing a parked managed window ends Maximize, not a dirty-tick
        // afterthought. A repeated event names no new target, so it evaluates
        // nothing.
        if previous.is_none_or(|previous| previous != focused) {
            self.evaluate_maximize_for_current_space();
        }
        let Some(window) = self.focus_ring.observe_event(previous, focused) else {
            return;
        };
        self.play_focus_ring_for(window);
    }

    /// A Space switch landing: replay the ring judgement once against what
    /// the live focus fact names now.
    ///
    /// Spec D asks for the *live* focus here. This runs from the
    /// `SpaceChanged` event, never from the 60 Hz tick: the tick takes focus
    /// from the event trace only, and the snapshot generation is not a legal
    /// focus source (ticket 04).
    pub(in crate::engine_host) fn replay_focus_ring_after_space_change(&mut self) {
        let space = self.spaces.current_space();
        if !self.focus_ring.observe_space(space) {
            return;
        }
        // The live read decides what plays; it does not become the trace,
        // because only `FocusChanged` writes that. An unreadable read is not
        // evidence of a change, so this landing judges nothing.
        let focused = match self.desktop.focused_window_now() {
            Ok(Some(live)) => Some(live),
            Ok(None) => None,
            Err(_) => return,
        }
        .map(|live| self.resolve_surface(live.id(), live.window.pid));
        let previous = self
            .focus_guard
            .has_focus_event()
            .then(|| self.focus_event());
        let Some(window) = self.focus_ring.observe_event(previous, focused) else {
            return;
        };
        self.play_focus_ring_for(window);
    }

    /// Play one ring around `window` if this engine can name its Space, its
    /// presented surface and its corner radius.
    fn play_focus_ring_for(&mut self, window: LogicalWindowId) {
        if !self.desktop_io_enabled || !self.facts.effective_tiling_enabled() {
            return;
        }
        let Some(spec) = self.focus_ring.spec().copied() else {
            return;
        };
        // The ring belongs to the Space that owns the window, not to whichever
        // Space the engine happens to consider current: on a multi-display
        // desktop the focused window can sit in another visible Space that
        // still has its resident Overlay panel.
        let Some(space) = self.spaces.window_space(window) else {
            return;
        };
        let managed = self.spaces.view(space).is_some_and(|view| {
            view.window_chain().contains(window) || view.floating_layer().contains(window)
        });
        if !managed {
            return;
        }
        // The surface the user sees. While a stand-in presents this window the
        // real window is parked off screen, so its WindowServer frame is not an
        // edge anyone can see; the stand-in is the presented surface the ring
        // must trace (ADR-0038 2026-06 amendment, ticket 08). A window with no
        // presented cover falls back to the compositor's frame. Neither fact
        // means no ring: a ring at a guessed rectangle is worse than none.
        let frame = match self.standins.standin_window_frame(window) {
            Some(presented) => presented,
            // The cover is up but its frame cannot be read right now (the
            // display read failed, or the proxy is gone). The real window is
            // parked while covered, so falling back would draw the ring at an
            // off-screen rectangle: fail closed instead.
            None if self.standins.presented_windows().contains(&window) => return,
            None => match self
                .active_surface(window)
                .and_then(|surface| self.desktop.window_server_frame(surface))
            {
                Some(live) => live,
                None => return,
            },
        };
        let corner_radius = self.spaces.config().window_corner_radius;
        let Some(surface) = self.active_surface(window) else {
            return;
        };
        self.interaction
            .play_focus_ring(space, surface, frame, corner_radius, &spec);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(enabled: bool) -> FocusRingEdge {
        let config = spool_domain::FocusRingConfig {
            enabled,
            ..spool_domain::FocusRingConfig::default()
        };
        FocusRingEdge::new(FocusRingPresentationSpec::from_config(&config))
    }

    #[test]
    fn the_same_window_does_not_play_twice() {
        let player = edge(true);
        assert_eq!(
            player.observe_event(None, Some(LogicalWindowId(1))),
            Some(LogicalWindowId(1))
        );
        assert_eq!(
            player.observe_event(Some(Some(LogicalWindowId(1))), Some(LogicalWindowId(1))),
            None,
            "an internal click that refocuses the same window must not replay"
        );
    }

    #[test]
    fn leaving_and_returning_plays_again() {
        let player = edge(true);
        assert_eq!(
            player.observe_event(Some(Some(LogicalWindowId(1))), Some(LogicalWindowId(2))),
            Some(LogicalWindowId(2))
        );
        assert_eq!(
            player.observe_event(Some(Some(LogicalWindowId(2))), Some(LogicalWindowId(1))),
            Some(LogicalWindowId(1)),
            "focus returning to a window is a new focus event"
        );
    }

    #[test]
    fn no_focused_window_plays_nothing_but_becomes_the_last_event() {
        let player = edge(true);
        assert_eq!(player.observe_event(None, None), None);
        assert_eq!(
            player.observe_event(Some(None), Some(LogicalWindowId(4))),
            Some(LogicalWindowId(4)),
            "the previous event named no window, so this is an edge"
        );
        assert_eq!(
            player.observe_event(Some(Some(LogicalWindowId(4))), None),
            None
        );
    }

    #[test]
    fn a_disabled_ring_plays_nothing() {
        let player = edge(false);
        assert_eq!(player.observe_event(None, Some(LogicalWindowId(1))), None);
        assert_eq!(
            player.observe_event(Some(Some(LogicalWindowId(1))), Some(LogicalWindowId(2))),
            None
        );
    }

    #[test]
    fn the_first_landing_after_startup_is_not_a_space_replay() {
        let mut player = edge(true);
        assert!(!player.observe_space(Some(SpaceId(1))));
        assert!(player.observe_space(Some(SpaceId(2))));
        assert!(!player.observe_space(Some(SpaceId(2))));
    }
}
