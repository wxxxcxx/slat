use super::{EngineHost, ShutdownReport};
use crate::standin_host::EngineStandIns;
use spool_domain::{DiagnosticEvent, DiagnosticsReporting, WindowWriting};
use std::collections::BTreeMap;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Stops re-entrant observation, restores exactly once, and dismisses all
    /// Spool-owned visual surfaces. Both RPC quit and process signals call this
    /// same method.
    pub(crate) fn shutdown(&mut self) -> ShutdownReport {
        if let Some(unrestored) = self.restore_outcome {
            return ShutdownReport {
                unrestored,
                restore_executed: false,
            };
        }

        self.cancel_all_pointer_interactions();
        // Cancelling gestures no longer retires the overlay windows, so the
        // stop path explicitly destroys every resident handle.
        self.interaction
            .retain_split_handle_spaces(&std::collections::BTreeSet::new());
        self.observer.stop();
        self.events.stop();
        self.pointer.stop();
        self.stage_manager.stop();
        self.standins.stop();
        // Every in-flight timeline releases the target application's own
        // animation before the process leaves: a quit inside an animation must
        // not leave `AXEnhancedUserInterface` turned off on somebody else's
        // application (Item #166). Silent on purpose — shutdown is not an
        // interruption worth one diagnostic per window.
        self.stop_all_frame_timelines();
        let unrestored = self.graceful_restore();
        if unrestored > 0 {
            let mut fields = BTreeMap::new();
            fields.insert(
                "reason".into(),
                format!("{unrestored} window(s) stayed offscreen"),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
                "graceful restore incomplete",
                fields,
                BTreeMap::new(),
            ));
        }
        self.backdrop.present(None, &[]);
        self.standins.dismiss_all();
        // Proxy windows are resident: dismiss only hides them, so shutdown
        // must retire the instances explicitly.
        EngineStandIns::retire_all(&mut *self.standins);
        self.clear_standin_space_rebuilds();
        // A refused click episode still in progress ends with the host: write
        // its single aggregated Notice so the count is not lost.
        self.flush_pointer_space_refusals();
        self.restore_outcome = Some(unrestored);
        ShutdownReport {
            unrestored,
            restore_executed: true,
        }
    }
}
