use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn tiling_enabled(&self) -> bool {
        self.engine.tiling_enabled()
    }

    pub(crate) fn effective_tiling_enabled(&self) -> bool {
        self.engine.effective_tiling_enabled()
    }

    pub(crate) fn pause_reason(&self) -> Option<PauseReason> {
        self.engine.pause_reason()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.spine_tree().all_window_ids().len())
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.floating_layer().len())
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<WindowId> {
        self.engine
            .current_space_view()
            .map(|view| view.floating_layer().order().to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.engine.focused_window_id()
    }

    /// The macOS focused window when it belongs to the current Known Space's
    /// Window Chain or Floating Layer. Maximize uses this instead of the
    /// engine's Focus Owner so an unmanaged front application keeps Alt+Enter.
    pub(crate) fn system_focused_managed_window(&self) -> Option<WindowId> {
        let space = self.engine.current_space()?;
        // Read the system focus now, not from the snapshot generation the last
        // reconcile consumed: a press that lands within a second of an
        // application activation must act on the window the user just
        // clicked, not the previous owner still cached in that generation.
        let focused = match self.desktop.focused_window_now() {
            Ok(focused) => focused,
            // An unreadable live read is not evidence that focus left Spool.
            // Fall back to the last published generation, and only then to the
            // engine's owner, so the hotkey still acts rather than doing
            // nothing.
            Err(_) => match self.desktop.focused_window() {
                Ok(focused) => focused,
                Err(_) => {
                    return self.engine.focused_window_id().filter(|window_id| {
                        self.engine.contains_window_in_space(space, *window_id)
                    });
                }
            },
        };
        let focused = focused?;
        let window_id = focused.id();
        self.engine
            .contains_window_in_space(space, window_id)
            .then_some(window_id)
    }

    /// Whether a matched global hotkey should be consumed. Only Maximize has a
    /// conditional contract; every other matched chord remains consumed.
    pub(crate) fn hotkey_should_consume(&self, action: spool_domain::HotkeyAction) -> bool {
        if action != spool_domain::HotkeyAction::Maximize {
            return true;
        }
        self.system_focused_managed_window().is_some()
    }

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
