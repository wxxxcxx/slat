use super::EngineHost;
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, ManualReconcileOutcome, PointerReading,
    SystemEvent, WindowFactChange, WindowReading, WindowWriting,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        if let WindowFactChange::Vanished(window_id) = change {
            self.cancel_drag_for_window(window_id);
        }
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        if let SystemEvent::ApplicationTerminated(pid) = event {
            self.observer.remove_application(pid);
        }
        self.scheduler.mark_dirty(event.dirty_reason());
    }

    pub(crate) fn on_tick(&mut self) {
        self.poll_session_window_set_if_due();
        self.standins.drain_events();
        if self.scheduler.take_for_tick().is_some() {
            self.sync_windows();
        }
    }

    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        let outcome = self.scheduler.request_manual(self.is_enabled());
        if outcome == ManualReconcileOutcome::Ran {
            self.engine
                .model_mut()
                .layout_memory
                .retry_all_unconfirmed();
            self.sync_windows();
        }
        outcome
    }
}
