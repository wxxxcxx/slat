use super::*;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// The daemon's last focus event. Consumers that need a durable focus fact
    /// take this; commands take a live read instead.
    pub(in crate::engine_host) fn focus_event(&self) -> Option<LogicalWindowId> {
        self.focus_guard.focus_event()
    }

    /// The Focus Owner resolved against the current Known Space from the last
    /// focus event. Continuous consumers (layout passes, facts snapshots, the
    /// ring edge, Maximize follow, dump) read this; commands never do.
    pub(in crate::engine_host) fn focus_owner(&self) -> FocusOwner {
        self.spaces.focus_owner(self.focus_event())
    }

    pub(in crate::engine_host) fn focused_container_id(&self) -> Option<ContainerId> {
        self.focused_container_id_for(self.focus_owner())
    }

    /// The Container a command's resolved Focus Owner names.
    ///
    /// Commands resolve their own Focus Owner from a live read, so they must
    /// not borrow the trace-derived one.
    pub(in crate::engine_host) fn focused_container_id_for(
        &self,
        focus: FocusOwner,
    ) -> Option<ContainerId> {
        match focus {
            FocusOwner::Tiling(window_id) => self
                .spaces
                .current_view()?
                .spine_tree()
                .find_leaf(window_id)
                .map(|(node_id, _)| ContainerId::tiling(node_id)),
            FocusOwner::Floating(window_id) => Some(ContainerId::floating(window_id)),
            FocusOwner::None => None,
        }
    }

    pub(in crate::engine_host) fn restore_follow_source(
        &mut self,
        source_space: slat_platform_api::legacy::SpaceId,
        source_display: &DisplayInfo,
    ) {
        // Chain from any unconfirmed in-flight transition, exactly like the
        // command path; the restore does not track a new in-flight target —
        // the follow failure that called it already owns the diagnosis.
        let origin = self.space_switch.in_flight_switch_target.take();
        match self.desktop.switch_space(
            source_space,
            &source_display.id,
            self.space_switch.animation,
            self.space_switch.stretch_duration_ms,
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
                    .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
            }
        }
        self.spaces.ensure_space(source_space);
        self.spaces.switch_space(source_space);
    }

    fn active_window_in_container(
        &self,
        space: slat_platform_api::legacy::SpaceId,
        container_id: ContainerId,
    ) -> Option<WindowId> {
        match container_id {
            ContainerId::Floating(window_id) => self.active_surface(window_id),
            ContainerId::Tiling(node_id) => {
                let tree = self.spaces.tree_for_space(space)?;
                let node = tree.find_node(node_id)?;
                let leaf_id = tree.descend_focused(node);
                let window_id = tree.find_node(leaf_id)?.window_id()?;
                self.active_surface(window_id)
            }
        }
    }

    /// Adopt the system focus at `ApplicationActivated` time.
    ///
    /// This runs on the event, never on the 60 Hz tick: the engine loop must
    /// take focus from the event trace only, so a plain tick iteration issues
    /// no live focus read. Skipped while a gesture owns the screen or while
    /// layout is off, because the deferred reconcile adopts the Space when
    /// those conditions clear.
    pub(in crate::engine_host) fn adopt_focus_from_live_system_fact(&mut self) {
        if !self.desktop_io_enabled || !self.facts.effective_tiling_enabled() {
            return;
        }
        if !self.scheduler.gates_open() {
            return;
        }
        match self.desktop.focused_window_now() {
            Ok(Some(focused)) => {
                self.focus_fact_read_succeeded();
                self.adopt_focus_fact(focused, "applicationActivated");
            }
            Ok(None) => {
                self.focus_fact_read_succeeded();
                self.present_backdrop();
            }
            // Nothing is recorded either way, so the only loss is this event's
            // Space adoption. The bounded retry keeps the failure visible.
            Err(error) => self.retry_unreadable_focus(error),
        }
    }

    /// Point the engine at the Space and display the last focus event names.
    ///
    /// Focus truth is the system's, so this only decides *where* the engine
    /// looks: it never records a Focus Owner. A window in a Space no display
    /// shows is reported and skipped, because adopting it would point the
    /// current tree and the handles at something the user cannot see.
    pub(in crate::engine_host) fn adopt_focus_space(
        &mut self,
        visible_space_ids: &BTreeSet<slat_platform_api::legacy::SpaceId>,
    ) {
        let Some(window_id) = self.focus_event() else {
            return;
        };
        let Some(space) = self.spaces.window_space(window_id) else {
            return;
        };
        if !visible_space_ids.contains(&space) {
            self.report_invisible_ax_focus(space);
            return;
        }
        self.point_engine_at_focused_space(space, window_id, "focus event");
    }

    /// Point the engine at `space` for `window_id`: confirm the display, then
    /// switch the current Known Space when it differs.
    pub(in crate::engine_host) fn point_engine_at_focused_space(
        &mut self,
        space: slat_platform_api::legacy::SpaceId,
        window_id: LogicalWindowId,
        source: &'static str,
    ) {
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_guard.focus_display_id = Some(display.id.clone());
        }
        if self.spaces.current_space() != Some(space) {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        if let Some(surface) = self.active_surface(window_id) {
            self.report_focus_adopted(source, surface);
        }
        self.present_backdrop();
    }

    /// A readable focus fact ends any unreadable-focus episode.
    pub(in crate::engine_host) fn focus_fact_read_succeeded(&mut self) {
        self.focus_guard.note_focus_fact_read();
    }

    /// The live focus fact could not be read when an event asked for it.
    ///
    /// Nothing is frozen and nothing is guessed: the engine records no focus,
    /// so the only thing at stake is that the event's Space adoption is
    /// skipped. The verdict stays bounded — one line per episode (otherwise a
    /// stuck AX read is invisible in the diagnostics) and at most
    /// [`FOCUS_READ_RETRY_LIMIT`] scheduled retries, each waiting for a fresh
    /// snapshot generation through the engine loop's existing gate, so this is
    /// not a timer and cannot spin on a dead read.
    pub(in crate::engine_host) fn retry_unreadable_focus(
        &mut self,
        error: slat_platform_api::legacy::ReadError,
    ) {
        let outcome = self.focus_guard.note_focus_fact_unreadable(&error);
        if let Some(reason) = outcome.report {
            self.report_error(FOCUS_UNREADABLE_MESSAGE, reason);
        }
        if outcome.schedule_retry {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::FocusUnreadable);
        }
    }

    pub(in crate::engine_host) fn try_activate_focused_container(
        &self,
        space: slat_platform_api::legacy::SpaceId,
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
        reconciled: Vec<slat_platform_api::legacy::LiveWindowReconcileOutcome>,
    ) {
        for outcome in reconciled {
            if outcome.restored_slot.is_some()
                && let Some(surface) = self.active_surface(outcome.window_id)
            {
                self.activate_window(surface);
            }
        }
    }

    pub(in crate::engine_host) fn raise_floating_windows(&self) {
        let order = self
            .spaces
            .current_view()
            .map(|view| view.floating_layer().raise_sequence().to_vec())
            .unwrap_or_default();
        for window_id in order {
            let Some(surface) = self.active_surface(window_id) else {
                continue;
            };
            if let Err(error) = self.writer.raise(surface) {
                self.report_window_error(
                    "floating window raise refused",
                    surface,
                    error.to_string(),
                );
            }
        }
    }
    /// The Focus Owner a command acts on: one live read of the system focus,
    /// resolved against the current Space's layers.
    ///
    /// Returns `None` and reports one bounded diagnostic when the read fails,
    /// names no window, or names a window this Space does not manage. There is
    /// deliberately no fallback: acting on a remembered window after the user
    /// switched Apps is the bug this whole ticket removes.
    pub(in crate::engine_host) fn resolve_command_focus(
        &mut self,
        command: &EngineCommand,
    ) -> Option<FocusOwner> {
        let window_id = match self.live_focused_window_id() {
            Ok(Some(window_id)) => window_id,
            Ok(None) => {
                if matches!(command, EngineCommand::Focus { .. }) {
                    self.focus_guard.note_command_focus_read();
                    return Some(FocusOwner::None);
                }
                return self.refuse_command_focus("the system reported no focused window");
            }
            Err(error) => return self.refuse_command_focus(&error.to_string()),
        };
        let logical = self.resolve_surface_unowned(window_id);
        let owner = self
            .spaces
            .current_view()
            .map(|view| {
                if view.window_chain().contains(logical) {
                    FocusOwner::Tiling(logical)
                } else if view.floating_layer().contains(logical) {
                    FocusOwner::Floating(logical)
                } else {
                    FocusOwner::None
                }
            })
            .unwrap_or(FocusOwner::None);
        if owner == FocusOwner::None {
            // The toggle chord is how a user adopts a window a rule marked
            // `ignore`; that window is unmanaged exactly until this command
            // runs, so it is the one unmanaged focus a command may act on.
            let adopts_ignored = matches!(command, EngineCommand::ToggleFloating)
                && self.spaces.rule_class_override(logical)
                    == Some(slat_platform_api::legacy::WindowClass::Ignored);
            if adopts_ignored || matches!(command, EngineCommand::Focus { .. }) {
                self.focus_guard.note_command_focus_read();
                return Some(FocusOwner::None);
            }
            return self.refuse_command_focus(
                "the focused window is not managed in the current Known Space",
            );
        }
        self.focus_guard.note_command_focus_read();
        Some(owner)
    }

    fn refuse_command_focus(&mut self, reason: &str) -> Option<FocusOwner> {
        if let Some(reason) = self
            .focus_guard
            .note_command_focus_refusal(reason.to_string())
        {
            self.report_error(COMMAND_FOCUS_REFUSED_MESSAGE, reason);
        }
        None
    }
}
