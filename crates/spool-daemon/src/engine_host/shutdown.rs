use super::{EngineHost, ShutdownReport};
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, PointerReading, WindowWriting,
};
use std::collections::BTreeMap;

impl<D, W, G> EngineHost<D, W, G>
where
    D: spool_domain::WindowReading + DisplayAndSpaceReading + PointerReading,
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
        self.observer.stop();
        self.events.stop();
        self.pointer.stop();
        self.standins.stop();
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
        self.backdrop.present(None, None);
        self.standins.dismiss_all();
        self.restore_outcome = Some(unrestored);
        ShutdownReport {
            unrestored,
            restore_executed: true,
        }
    }
}
