use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn tiling_enabled(&self) -> bool {
        self.facts.tiling_enabled()
    }

    pub(crate) fn effective_tiling_enabled(&self) -> bool {
        self.facts.effective_tiling_enabled()
    }

    pub(crate) fn pause_reason(&self) -> Option<PauseReason> {
        self.facts.pause_reason()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.spaces
            .current_view()
            .map_or(0, |view| view.spine_tree().all_window_ids().len())
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        self.spaces
            .current_view()
            .map_or(0, |view| view.floating_layer().len())
    }

    /// Test seam: model the system reporting one focus event.
    ///
    /// Production writes the trace only from `SystemEvent::FocusChanged`;
    /// scenarios that do not drive events need to say what the last event was.
    #[cfg(test)]
    pub(crate) fn note_focus_event(&mut self, focused: Option<WindowId>) {
        let focused = focused.map(|surface| self.resolve_surface_unowned(surface));
        self.focus_guard.note_focus_event(focused);
    }

    /// Test seam: the daemon's last focus event.
    #[cfg(test)]
    pub(crate) fn focus_event_for_test(&self) -> Option<WindowId> {
        self.focus_event()
            .and_then(|logical| self.active_surface(logical))
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<spool_domain::LogicalWindowId> {
        self.spaces
            .current_view()
            .map(|view| view.floating_layer().order().to_vec())
            .unwrap_or_default()
    }

    /// The Focus Owner `spool status` reports: one live read of the system
    /// focus, and nothing else.
    ///
    /// A failed read is `None` on the wire. Falling back to a snapshot or to a
    /// remembered value would make `status` disagree with the system, which is
    /// exactly what focus truth exists to prevent.
    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.live_focused_window_id().ok().flatten()
    }

    /// One live read of which window the system reports focused, in the id form
    /// both `status` and the commands need.
    ///
    /// The e2e fixtures answer as the system here: their fake desktop never
    /// activates a window (`SPOOL_E2E_FOCUS_TREE` / `SPOOL_E2E_FLOATING_TREE`
    /// disable desktop IO), so the fixture's own focus fact is the live fact
    /// `status` reports. Production and release builds have no fixture answer
    /// and always read the desktop.
    pub(in crate::engine_host) fn live_focused_window_id(
        &self,
    ) -> Result<Option<WindowId>, spool_domain::ReadError> {
        #[cfg(debug_assertions)]
        if let Some(answer) = self.e2e_live_focus_answer() {
            return Ok(answer);
        }
        self.desktop
            .focused_window_now()
            .map(|live| live.map(|window| window.id()))
    }

    /// The macOS focused window when it belongs to the current Known Space's
    /// Window Chain or Floating Layer. Maximize uses a live read so an
    /// unmanaged front application keeps Alt+Enter, and a failed read refuses
    /// the command instead of acting on a remembered window.
    pub(crate) fn system_focused_managed_window(&self) -> Option<WindowId> {
        let space = self.spaces.current_space()?;
        let window_id = self.live_focused_window_id().ok()??;
        let logical = self.logical_for_surface(window_id)?;
        self.spaces
            .contains_window_in_space(space, logical)
            .then_some(window_id)
    }

    /// Whether a matched global hotkey should be consumed. Maximize, the
    /// three native fullscreen actions, CloseWindow and QuitApp have
    /// conditional contracts; every other matched chord remains consumed.
    pub(crate) fn hotkey_should_consume(&self, action: spool_domain::HotkeyAction) -> bool {
        if action == spool_domain::HotkeyAction::CloseWindow {
            // Keep the chord whenever a live focused window exists; layout
            // state and Stage Manager pause never widen that condition.
            return self.live_focused_window_id().ok().flatten().is_some();
        }
        if action == spool_domain::HotkeyAction::QuitApp {
            // The frontmost application can be a menu-bar-only app without a
            // window, so the consume condition is AppKit's own answer.
            return matches!(self.desktop.frontmost_application(), Ok(Some(_)));
        }
        if matches!(
            action,
            spool_domain::HotkeyAction::EnterFullscreen
                | spool_domain::HotkeyAction::ExitFullscreen
                | spool_domain::HotkeyAction::ToggleFullscreen
        ) {
            // Native fullscreen belongs to the system, not the tiling tree:
            // keep the chord whenever a live focused window exists so a
            // fullscreen Space can always be left with the same hotkey.
            return self.live_focused_window_id().ok().flatten().is_some();
        }
        if action != spool_domain::HotkeyAction::Maximize {
            return true;
        }
        // A Space the user put in Monocle keeps the chord even when the focus
        // it names is a sheet, a floating window or another application: that is
        // the press which turns the mode off again.
        self.system_focused_managed_window().is_some()
            || self
                .spaces
                .current_space()
                .is_some_and(|space| self.spaces.is_monocle_in_space(space))
    }

    /// Whether the live focus fact names a window this engine manages. The
    /// consumption contract above is wider than this on purpose: a Space in
    /// Monocle keeps the chord even when no managed window holds the focus.
    #[cfg(test)]
    pub(crate) fn focused_window_is_managed(&self) -> bool {
        self.system_focused_managed_window().is_some()
    }

    pub(crate) fn engine_loop_status(
        &self,
        mut status: spool_ipc::EngineLoopStatus,
    ) -> spool_ipc::EngineLoopStatus {
        status.dirty_reason_counts = self
            .scheduler
            .dirty_reason_counts()
            .iter()
            .map(|(reason, count)| (reason.as_str().into(), *count))
            .collect();
        status.completed_reconciles = self.completed_reconciles;
        status
    }
}
