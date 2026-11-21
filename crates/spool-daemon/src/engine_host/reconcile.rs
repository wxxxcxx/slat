use super::EngineHost;
use spool_domain::{
    DiagnosticsReporting, ManualReconcileOutcome, SystemEvent, WindowFactChange, WindowWriting,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        if let WindowFactChange::Vanished(window_id) = change {
            self.cancel_drag_for_window(window_id);
        }
        if matches!(
            change,
            WindowFactChange::Moved(_) | WindowFactChange::Resized(_)
        ) {
            let now = std::time::Instant::now();
            let window_id = change.window_id();
            let suppress = self
                .layout_geometry_echoes
                .get(&window_id)
                .is_some_and(|until| now <= *until);
            self.layout_geometry_echoes.remove(&window_id);
            if suppress {
                if let WindowFactChange::Moved(window_id) = change {
                    self.note_suppressed_drag_window_moved(window_id);
                }
                return;
            }
        }
        if let WindowFactChange::Moved(window_id) = change
            && self.note_drag_window_moved(window_id)
        {
            return;
        }
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::ApplicationTerminated(pid) => {
                self.observer.remove_application(pid);
                self.cancel_all_pointer_interactions();
            }
            SystemEvent::SpaceChanged | SystemEvent::DisplaysChanged => {
                self.cancel_all_pointer_interactions();
            }
            _ => {}
        }
        self.scheduler.mark_dirty(event.dirty_reason());
    }

    pub(crate) fn on_tick(&mut self) {
        self.expire_pending_drag_release();
        let now = std::time::Instant::now();
        self.layout_geometry_echoes
            .retain(|_, suppress_until| now <= *suppress_until);
        self.poll_session_window_set_if_due();
        self.standins.drain_events();
        if let Some(mark) = self.scheduler.take_for_tick() {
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
        }
    }

    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        let outcome = self.scheduler.request_manual(self.is_enabled());
        if outcome == ManualReconcileOutcome::Ran {
            self.completed_reconciles += 1;
            self.sync_windows();
        }
        outcome
    }
}
