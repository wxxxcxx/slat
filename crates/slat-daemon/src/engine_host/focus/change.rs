//! Focus change handling: refresh focus-driven visuals and the resident
//! Underlay focus border.
//!
//! The flashing overlay focus ring is gone. A focus change now only drives
//! `present_backdrop()`, which re-derives the resident `Focused` Underlay
//! border from the live focus trace.

use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Adopt one system focus event and re-present the backdrop so the
    /// resident focus border follows or hides immediately.
    pub(in crate::engine_host) fn on_focus_changed(&mut self, focused: Option<WindowId>) {
        let focused = focused.map(|surface| self.resolve_surface_unowned(surface));
        let previous = self.focus_guard.note_focus_event(focused);
        // The cluster's colour matrix follows focus: the stand-in that gains
        // focus turns coloured, the one that loses it greys out (or hides when
        // the pointer is elsewhere).
        self.refresh_standin_control_visibility();
        // Maximize follows the same trace and runs on the event, before the
        // reconcile: focusing a parked managed window ends Maximize.
        if previous.is_none_or(|previous| previous != focused) {
            self.evaluate_maximize_for_current_space();
        }
        self.present_backdrop();
        self.poll_geometry_diff_now();
    }

    /// A Space switch landing: adopt the live focus fact and re-present the
    /// backdrop, so a newly visible Space's focus border lands in place
    /// without sliding in from the previous Space.
    pub(in crate::engine_host) fn replay_focus_after_space_change(&mut self) {
        // The live read adopts the landing focus into the trace; an
        // unreadable read leaves the existing trace untouched.
        if let Ok(Some(live)) = self.desktop.focused_window_now() {
            let focused = self.resolve_surface(live.id(), live.window.pid);
            self.focus_guard.note_focus_event(Some(focused));
        }
        self.present_backdrop();
    }
}
