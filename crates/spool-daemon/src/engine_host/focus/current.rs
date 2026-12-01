use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn focused_container_id(&self) -> Option<ContainerId> {
        match self.engine.focus_owner() {
            FocusOwner::Tiling(window_id) => self
                .engine
                .current_space_view()?
                .spine_tree()
                .find_leaf(window_id)
                .map(|(node_id, _)| ContainerId::tiling(node_id)),
            FocusOwner::Floating(window_id) => Some(ContainerId::floating(window_id)),
            FocusOwner::None => None,
        }
    }

    pub(in crate::engine_host) fn restore_follow_source(
        &mut self,
        source_space: spool_domain::SpaceId,
        source_display: &DisplayInfo,
    ) {
        // Chain from any unconfirmed in-flight transition, exactly like the
        // command path; the restore does not track a new in-flight target —
        // the follow failure that called it already owns the diagnosis.
        let origin = self.in_flight_switch_target.take();
        match self.desktop.switch_space(
            source_space,
            &source_display.id,
            self.space_switch_animation,
            self.space_stretch_duration_ms,
            origin,
        ) {
            // A `Superseded` restore readback means a newer switch request
            // took over mid-wait; the superseding switch owns the visible
            // outcome, so it needs no failure diagnostic here.
            SpaceSwitchOutcome::Switched
            | SpaceSwitchOutcome::Noop
            | SpaceSwitchOutcome::Superseded => {}
            SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed => {
                self.report_error(
                    "follow failure could not restore source Space",
                    format!(
                        "platform did not return to Space #{} on display {}",
                        source_space.0, source_display.id.0
                    ),
                );
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            }
        }
        self.engine.ensure_space(source_space);
        self.engine.switch_space(source_space);
    }

    pub(in crate::engine_host) fn focus_window_in_current_space(&mut self, window_id: WindowId) {
        let Some(view) = self.engine.current_space_view() else {
            return;
        };
        if view.floating_layer().contains(window_id) {
            self.engine.focus_floating_window(window_id);
            return;
        }
        if view.window_chain().contains(window_id) {
            self.engine.set_focused_window(Some(window_id));
        }
    }

    fn active_window_in_container(
        &self,
        space: spool_domain::SpaceId,
        container_id: ContainerId,
    ) -> Option<WindowId> {
        match container_id {
            ContainerId::Floating(window_id) => Some(window_id),
            ContainerId::Tiling(node_id) => {
                let tree = self.engine.tree_for_space(space)?;
                let node = tree.find_node(node_id)?;
                let leaf_id = tree.descend_focused(node);
                tree.find_node(leaf_id)?.window_id()
            }
        }
    }

    pub(in crate::engine_host) fn check_and_update_focus(
        &mut self,
        visible_space_ids: &BTreeSet<spool_domain::SpaceId>,
    ) {
        if !self.desktop_io_enabled {
            return;
        }
        let focused = match self.desktop.focused_window() {
            Ok(Some(focused)) => {
                self.focus_fact_read_succeeded();
                focused
            }
            // No application owns system focus (for example the desktop is
            // focused). That is a complete answer, not a failure to retry.
            Ok(None) => {
                self.focus_fact_read_succeeded();
                self.present_backdrop();
                return;
            }
            Err(error) => {
                self.retry_unreadable_focus(error);
                self.present_backdrop();
                return;
            }
        };
        if self.engine.is_maximizing()
            && self
                .engine
                .maximize_target()
                .is_some_and(|target| target != focused.id())
        {
            // A sheet, dialog, or newly appeared auxiliary window may briefly
            // own system focus while Maximize is active. The target remains the
            // Focus Owner, and its parked neighbours stay parked.
            self.present_backdrop();
            return;
        }
        if let Some((suppressed_window, suppressed_pointer)) = self.suppressed_system_focus {
            let pointer_unchanged = self
                .desktop
                .pointer_location()
                .is_ok_and(|pointer| pointer == suppressed_pointer);
            if suppressed_window == focused.id() && pointer_unchanged {
                if let Ok(displays) = self.desktop.displays()
                    && let Some(space) = self
                        .focus_display_id
                        .as_ref()
                        .and_then(|id| displays.iter().find(|display| &display.id == id))
                        // A pointer-only focus onto a display showing a native
                        // fullscreen Space (spec §6.4) must not point the
                        // engine at a Space Spool does not take over; an
                        // unmanaged current Space leaves it where it was.
                        .and_then(spool_domain::owned_current_space)
                {
                    self.engine.ensure_space(space);
                    self.engine.switch_space(space);
                }
                self.present_backdrop();
                return;
            }
        }
        self.suppressed_system_focus = None;
        let floating_focused = self
            .engine
            .current_space_view()
            .is_some_and(|view| view.floating_layer().contains(focused.id()));
        if floating_focused {
            self.engine.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_backdrop();
            return;
        }
        if self.engine.focus_owner() == FocusOwner::Tiling(focused.id()) {
            self.present_backdrop();
            return;
        }
        // KnownSpaces answers which Known Space owns the focused window, so no
        // per-Space Tree scan has to guess it.
        let Some(space) = self.engine.window_space(focused.id()) else {
            self.present_backdrop();
            return;
        };
        if !self
            .engine
            .current_space_view()
            .is_some_and(|view| view.window_chain().contains(focused.id()))
            && !self
                .engine
                .view(space)
                .is_some_and(|view| view.window_chain().contains(focused.id()))
        {
            self.present_backdrop();
            return;
        }
        // AX focus may briefly land on a window in a Space no display shows.
        // Adopting it would point the current tree, focus backdrop, and split
        // handles at something the user cannot see, so leave every piece of
        // focus state on the visible Space.
        if !visible_space_ids.contains(&space) {
            self.report_invisible_ax_focus(space);
            self.present_backdrop();
            return;
        }
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_display_id = Some(display.id.clone());
        }
        if self.engine.current_space() != Some(space) {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.report_focus_adopted("reconcile", focused.id());
        self.engine.set_focused_window(Some(focused.id()));
        self.present_backdrop();
    }

    /// A readable focus fact ends the retry episode and re-arms its diagnostic.
    fn focus_fact_read_succeeded(&mut self) {
        self.focus_read_retries = 0;
        self.last_reported_focus_failure = None;
    }

    /// The system focused window could not be read.
    ///
    /// Keep the previous Focus Owner: an unreadable fact is not evidence that
    /// focus moved, and guessing would point the backdrop and Maximize at a
    /// window the user did not choose. Do not freeze either: report the
    /// failure once per episode (otherwise a stuck AX read is invisible in the
    /// diagnostics) and schedule a bounded number of retries. Each retry waits
    /// for a fresh snapshot generation through the engine loop's existing gate,
    /// so this is not a timer and cannot spin on a dead read.
    fn retry_unreadable_focus(&mut self, error: spool_domain::ReadError) {
        let reason = error.to_string();
        if self.last_reported_focus_failure.as_deref() != Some(reason.as_str()) {
            self.last_reported_focus_failure = Some(reason.clone());
            self.report_error(FOCUS_UNREADABLE_MESSAGE, reason);
        }
        if self.focus_read_retries >= FOCUS_READ_RETRY_LIMIT {
            return;
        }
        self.focus_read_retries += 1;
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::FocusUnreadable);
    }

    pub(in crate::engine_host) fn try_activate_focused_container(
        &self,
        space: spool_domain::SpaceId,
        failure_message: &str,
    ) -> Result<bool, ()> {
        let Some(window_id) = self
            .focused_container_id()
            .and_then(|container_id| self.active_window_in_container(space, container_id))
        else {
            return Ok(false);
        };
        if !self.verify_window_in_confirmed_space(window_id, space, failure_message) {
            return Ok(false);
        }
        self.writer.activate(window_id).map_err(|error| {
            self.report_window_error(failure_message, window_id, error.to_string());
        })?;
        Ok(true)
    }

    pub(in crate::engine_host) fn activate_window(&self, window_id: WindowId) -> bool {
        match self.writer.activate(window_id) {
            Ok(()) => true,
            Err(error) => {
                self.report_window_error("focus activation refused", window_id, error.to_string());
                false
            }
        }
    }

    pub(in crate::engine_host) fn activate_restored_windows(
        &self,
        reconciled: Vec<spool_domain::LiveWindowReconcileOutcome>,
    ) {
        for outcome in reconciled {
            if outcome.restored_slot.is_some() {
                self.activate_window(outcome.window_id);
            }
        }
    }

    pub(in crate::engine_host) fn raise_floating_windows(&self) {
        let order = self
            .engine
            .current_space_view()
            .map(|view| view.floating_layer().raise_sequence().to_vec())
            .unwrap_or_default();
        for window_id in order {
            if let Err(error) = self.writer.raise(window_id) {
                self.report_window_error(
                    "floating window raise refused",
                    window_id,
                    error.to_string(),
                );
            }
        }
    }
}
