use super::EngineHost;
use spool_domain::{
    DiagnosticsReporting, ManualReconcileOutcome, PauseReason, SystemEvent, WindowFactChange,
    WindowWriting,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        if matches!(
            change,
            WindowFactChange::Appeared(_)
                | WindowFactChange::Minimized(_)
                | WindowFactChange::Vanished(_)
        ) && (matches!(change, WindowFactChange::Appeared(_))
            || self
                .slot_drag
                .as_ref()
                .is_some_and(|drag| drag.tracks_window(change.window_id())))
        {
            self.cancel_slot_drag();
        }
        if matches!(
            change,
            WindowFactChange::Moved(_) | WindowFactChange::Resized(_)
        ) {
            let now = std::time::Instant::now();
            let window_id = change.window_id();
            let suppress = self
                .layout_geometry_echoes
                .get_mut(&window_id)
                .is_some_and(|echo| now <= echo.suppress_until && echo.absorb(change));
            if suppress {
                return;
            }
            self.layout_geometry_echoes.remove(&window_id);
        }
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::ApplicationTerminated(pid) => {
                self.observer.remove_application(pid);
                self.cancel_all_pointer_interactions();
            }
            SystemEvent::ApplicationHidden => {
                self.cancel_all_pointer_interactions();
            }
            // The layout gate is intentionally closed during a split-handle
            // drag, so do not wait for the next reconcile to discover that the
            // drag's own Space disappeared. Read only the current display/Space
            // facts and cancel the gesture when its owner is no longer visible.
            SystemEvent::DisplaysChanged => {
                self.maximize_exits.displays_changed = true;
                self.cancel_slot_drag();
                self.cancel_pointer_interactions_outside_visible_spaces();
            }
            SystemEvent::SpaceChanged => {
                self.cancel_pointer_interactions_outside_visible_spaces();
            }
            _ => {}
        }
        self.scheduler.mark_dirty(event.dirty_reason());
    }

    pub(crate) fn on_stage_manager_observation(
        &mut self,
        observation: spool_domain::StageManagerObservation,
    ) {
        match observation {
            spool_domain::StageManagerObservation::Enabled(enabled) => {
                if !self.engine.set_stage_manager_enabled(enabled) {
                    return;
                }
                if enabled {
                    self.exit_maximize_in_all_spaces();
                }
                self.report_state_transition(
                    "stage manager state changed",
                    "stageManager",
                    enabled.to_string(),
                );
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::StageManagerChanged);
                if enabled {
                    self.cancel_all_pointer_interactions();
                    self.interaction
                        .retain_split_handle_spaces(&std::collections::BTreeSet::new());
                    self.standins.dismiss_all();
                    self.backdrop.present(None, None);
                }
            }
            spool_domain::StageManagerObservation::Failed(reason) => {
                self.cancel_all_pointer_interactions();
                let mut fields = std::collections::BTreeMap::new();
                fields.insert("reason".into(), reason);
                self.diagnostics.report(spool_domain::DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Error,
                    "stage manager state unreadable",
                    fields,
                    std::collections::BTreeMap::new(),
                ));
            }
        }
    }

    pub(crate) fn on_tick(&mut self) {
        let now = std::time::Instant::now();
        self.layout_geometry_echoes
            .retain(|_, echo| now <= echo.suppress_until);
        self.poll_session_window_set_if_due();
        self.standins.drain_events();
        if !self.engine.effective_tiling_enabled() {
            return;
        }
        if let Some(mark) = self.scheduler.take_for_tick() {
            self.finish_maximize_lifecycle_exits();
            if !self.desktop.prepare_window_snapshot() {
                self.scheduler.requeue_for_tick(mark);
                return;
            }
            self.report_state_transition(
                "engine loop reconcile",
                "reasons",
                mark.reasons()
                    .map(|reason| format!("{reason:?}"))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            self.completed_reconciles += 1;
            self.sync_windows();
            self.desktop.commit_window_snapshot();
        }
    }

    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        if self.engine.pause_reason() == Some(PauseReason::StageManager) {
            return ManualReconcileOutcome::Paused;
        }
        let outcome = self
            .scheduler
            .request_manual(self.engine.effective_tiling_enabled());
        if outcome == ManualReconcileOutcome::Ran {
            self.finish_maximize_lifecycle_exits();
            self.completed_reconciles += 1;
            self.sync_windows();
        }
        outcome
    }

    fn finish_maximize_lifecycle_exits(&mut self) {
        if !self.maximize_exits.displays_changed {
            return;
        }
        if !self.exit_maximize_in_all_spaces() {
            return;
        }
        self.maximize_exits.displays_changed = false;
    }
}
