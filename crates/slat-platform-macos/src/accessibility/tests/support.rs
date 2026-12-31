use slat_platform_api::legacy::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
};
use std::sync::{Arc, Mutex};

/// Records every diagnostic a reporter was handed.
#[derive(Default)]
pub(crate) struct RecordedSink(Mutex<Vec<DiagnosticEvent>>);

impl RecordedSink {
    pub(crate) fn sink() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn events(&self) -> Vec<(DiagnosticLevel, String, String)> {
        self.0
            .lock()
            .expect("events")
            .iter()
            .map(|event| {
                (
                    event.level,
                    event.message.clone(),
                    event.fields.get("pid").cloned().unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Every recorded line for one message, as `(level, pid)`.
    pub(crate) fn lines(&self, message: &str) -> Vec<(DiagnosticLevel, String)> {
        self.events()
            .into_iter()
            .filter(|(_, recorded, _)| recorded == message)
            .map(|(level, _, pid)| (level, pid))
            .collect()
    }

    pub(crate) fn handle(self: &Arc<Self>) -> Arc<dyn DiagnosticsReporting + Send + Sync> {
        Arc::clone(self) as Arc<dyn DiagnosticsReporting + Send + Sync>
    }
}

impl DiagnosticsReporting for RecordedSink {
    fn category(&self) -> DiagnosticCategory {
        DiagnosticCategory::Desktop
    }

    fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
        true
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.lock().expect("events").push(event);
    }
}
