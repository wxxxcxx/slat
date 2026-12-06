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
        self.focus_guard.note_focus_event(focused);
    }

    /// Test seam: the daemon's last focus event.
    #[cfg(test)]
    pub(crate) fn focus_event_for_test(&self) -> Option<WindowId> {
        self.focus_event()
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<WindowId> {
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
        self.desktop
            .focused_window_now()
            .ok()
            .flatten()
            .map(|window| window.id())
    }

    /// The macOS focused window when it belongs to the current Known Space's
    /// Window Chain or Floating Layer. Maximize uses a live read so an
    /// unmanaged front application keeps Alt+Enter, and a failed read refuses
    /// the command instead of acting on a remembered window.
    pub(crate) fn system_focused_managed_window(&self) -> Option<WindowId> {
        let space = self.spaces.current_space()?;
        let focused = self.desktop.focused_window_now().ok()??;
        let window_id = focused.id();
        self.spaces
            .contains_window_in_space(space, window_id)
            .then_some(window_id)
    }

    /// Whether a matched global hotkey should be consumed. Only Maximize has a
    /// conditional contract; every other matched chord remains consumed.
    pub(crate) fn hotkey_should_consume(&self, action: spool_domain::HotkeyAction) -> bool {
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

    #[cfg(test)]
    pub(crate) fn focused_window_is_managed(&self) -> bool {
        // A Space the user put in Monocle keeps the chord even when the focus
        // it names is a sheet, a floating window or another application: that is
        // the press which turns the mode off again.
        self.system_focused_managed_window().is_some()
            || self
                .spaces
                .current_space()
                .is_some_and(|space| self.spaces.is_monocle_in_space(space))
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
