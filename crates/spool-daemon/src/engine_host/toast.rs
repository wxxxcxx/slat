//! The Space-switch Toast: when one is owed, what it says, and which panel
//! draws it.
//!
//! The platform draws (a `CATextLayer` fade on the Space's Overlay panel,
//! `.scratch/toast/spec.md`). This module owns the decision, so it stays a
//! deterministic fact:
//!
//! - the engine really adopted a new Space — the reconcile pass that switched
//!   `KnownSpaces` is the landing, not the `SpaceChanged` event;
//! - `toast.enabled` is on and the engine owns a panel to draw on
//!   (`desktop_io_enabled` and effective tiling);
//! - the Known Spaces order can name an ordinal and a total, and the total is
//!   more than one (`1 / 1` is not a hint);
//! - the new Space's owner display can be read, because the Toast is placed
//!   against its visible frame.
//!
//! A failed or rejected switch never reaches this point: it does not change
//! `current_space`, so there is no landing to announce.

use super::*;
use spool_domain::{ToastPresentationSpec, ToastText};

/// The daemon's Space-Toast state: the last Space the engine presented.
///
/// A `None` means no Space has been observed yet; the first observation is the
/// daemon's startup, not a switch, so it never draws.
pub(in crate::engine_host) struct SpaceToastEdge {
    last_space: Option<Option<SpaceId>>,
}

impl SpaceToastEdge {
    pub(in crate::engine_host) fn new() -> Self {
        Self { last_space: None }
    }

    /// Record the engine's current Space and report whether it changed since
    /// the previous observation. The first observation is not a landing.
    pub(in crate::engine_host) fn observe_space(&mut self, space: Option<SpaceId>) -> bool {
        let previous = self.last_space.replace(space);
        // Losing every Space draws nothing (there is no ordinal to show), so
        // it is not a landing either.
        space.is_some() && matches!(previous, Some(previous) if previous != space)
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Announce the Space the engine just adopted.
    ///
    /// Called right after the reconcile pass that adopts the Space, so the
    /// Toast describes a state that actually changed. Everything that decides
    /// *whether* a Toast is owed lives here; the presenter only draws.
    pub(in crate::engine_host) fn present_space_toast_after_space_change(&mut self) {
        let space = self.spaces.current_space();
        if !self.space_toast.observe_space(space) {
            return;
        }
        let Some(space) = space else {
            return;
        };
        if !self.desktop_io_enabled || !self.facts.effective_tiling_enabled() {
            return;
        }
        let Some(spec) = ToastPresentationSpec::from_config(&self.spaces.config().toast) else {
            return;
        };
        let Some((ordinal, total)) = self.spaces.known_space_ordinal(space) else {
            return;
        };
        let Some(text) = ToastText::space(ordinal, total) else {
            return;
        };
        // The Toast is placed against the owner display's visible frame: on a
        // multi-display desktop the new Space may sit on a display that is not
        // the one the pointer is on.
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                // A landing that cannot be placed owes a diagnostic, not
                // silence (engineering rule 5).
                self.report_error("toast display inventory unreadable", error.to_string());
                return;
            }
        };
        let Some(display) = spool_domain::owner_display(&displays, space) else {
            return;
        };
        let visible_frame = display.visible_frame;
        self.interaction
            .present_toast(space, &text, visible_frame, &spec);
    }
}

#[cfg(test)]
mod tests {
    use super::SpaceToastEdge;
    use spool_domain::SpaceId;

    #[test]
    fn the_first_observation_is_not_a_landing() {
        let mut edge = SpaceToastEdge::new();
        assert!(!edge.observe_space(Some(SpaceId(1))));
        assert!(edge.observe_space(Some(SpaceId(2))));
        assert!(!edge.observe_space(Some(SpaceId(2))));
    }

    #[test]
    fn leaving_every_space_and_returning_is_a_landing() {
        let mut edge = SpaceToastEdge::new();
        edge.observe_space(Some(SpaceId(1)));
        assert!(
            !edge.observe_space(None),
            "losing every Space is not a landing: there is no ordinal to show"
        );
        assert!(
            edge.observe_space(Some(SpaceId(1))),
            "returning to a Space is a new landing"
        );
    }
}
