use super::{EngineHost, ShutdownReport};
use crate::standin_host::StandInTeardown;
use slat_platform_api::legacy::{DiagnosticEvent, DiagnosticsReporting, WindowWriting};
use std::collections::BTreeMap;

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Stops re-entrant observation, restores exactly once, and dismisses all
    /// Slat-owned visual surfaces. Both RPC quit and process signals call this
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
        self.presentation_port
            .retain_spaces(&std::collections::BTreeSet::new());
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
        // The restore writes are captured as desired state; issue them before
        // the host tears its surfaces down.
        self.converge_desired_geometry_at(std::time::Instant::now());
        if unrestored > 0 {
            let mut fields = BTreeMap::new();
            fields.insert(
                "reason".into(),
                format!("{unrestored} window(s) stayed offscreen"),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Error,
                "graceful restore incomplete",
                fields,
                BTreeMap::new(),
            ));
        }
        self.presentation_port.sync_backdrop(None, &[]);
        // Proxy windows are resident: dismiss only hides them, so shutdown
        // must retire the instances explicitly and clear pending rebuilds.
        self.standins.teardown(StandInTeardown::RetireAll);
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
