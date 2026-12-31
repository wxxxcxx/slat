use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ProcessId, Rect, WindowId,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

/// Diagnosed once per application: the application advertises
/// `AXEnhancedUserInterface` as settable but refuses every write to it.
pub(crate) const ENHANCED_UI_UNWRITABLE_MESSAGE: &str =
    "AXEnhancedUserInterface cannot be turned off; the frame protocol runs without it";

/// Diagnosed once per application: the attribute was turned off and could not
/// be turned back on, so the application keeps animating its own moves.
pub(crate) const ENHANCED_UI_RESTORE_FAILED_MESSAGE: &str =
    "AXEnhancedUserInterface could not be restored after a probe; application animation stays off";

/// Diagnosed once per window: a frame write the application clamped, which
/// stayed off target through the bounded corrective writes.
pub(crate) const FRAME_UNSETTLED_MESSAGE: &str =
    "window frame did not settle after the bounded corrective writes";

/// Where the enhanced-UI diagnostics go, and which applications were already
/// reported.
///
/// An instance, not a process global: the daemon installs one `reporting`
/// into [`install`], while tests build their own and assert exactly what it
/// emitted. Without a sink (probes, the CLI's own reads, tests that only
/// care about the attribute writes) the failure stays silent, because there
/// is no log for it to reach.
pub(crate) struct EnhancedUiReporter {
    diagnostics: Option<Arc<dyn DiagnosticsReporting + Send + Sync>>,
    reported: Mutex<HashSet<(String, ProcessId)>>,
    reported_windows: Mutex<HashSet<(String, WindowId)>>,
}

impl std::fmt::Debug for EnhancedUiReporter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EnhancedUiReporter")
            .finish_non_exhaustive()
    }
}

impl EnhancedUiReporter {
    pub(crate) fn new(diagnostics: Option<Arc<dyn DiagnosticsReporting + Send + Sync>>) -> Self {
        Self {
            diagnostics,
            reported: Mutex::new(HashSet::new()),
            reported_windows: Mutex::new(HashSet::new()),
        }
    }

    /// One `Notice` per application whose `AXEnhancedUserInterface` write was
    /// refused. Nothing depends on the attribute, so the refusal is a state
    /// fact, not an error; repeating it on every write would only flood the
    /// log.
    pub(crate) fn report_unwritable(&self, pid: ProcessId, reason: &str) {
        self.report_once(
            pid,
            DiagnosticLevel::Notice,
            ENHANCED_UI_UNWRITABLE_MESSAGE,
            [("reason", reason), ("fallback", "frameProtocolOnly")],
        );
    }

    /// One `Error` per application whose restore was refused.
    pub(crate) fn report_restore_failed(&self, pid: ProcessId, reason: &str) {
        self.report_once(
            pid,
            DiagnosticLevel::Error,
            ENHANCED_UI_RESTORE_FAILED_MESSAGE,
            [("reason", reason), ("attempt", "restore")],
        );
    }

    /// One `Notice` per window whose landed frame stayed off target after the
    /// bounded corrective writes. Bounded per window, not per write: a window
    /// that keeps missing does not get a line for every pass.
    pub(crate) fn report_frame_unsettled(
        &self,
        window_id: WindowId,
        target: Rect,
        observed: Rect,
        attempts: u8,
    ) {
        let Some(diagnostics) = self.diagnostics.as_ref() else {
            return;
        };
        let mut reported = self
            .reported_windows
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !reported.insert((FRAME_UNSETTLED_MESSAGE.to_string(), window_id)) {
            return;
        }
        let mut event_fields = BTreeMap::new();
        event_fields.insert("window".into(), window_id.0.to_string());
        event_fields.insert("requested".into(), format!("{target:?}"));
        event_fields.insert("observed".into(), format!("{observed:?}"));
        event_fields.insert("attempts".into(), attempts.to_string());
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            FRAME_UNSETTLED_MESSAGE,
            event_fields,
            BTreeMap::new(),
        ));
    }

    fn report_once(
        &self,
        pid: ProcessId,
        level: DiagnosticLevel,
        message: &str,
        fields: [(&str, &str); 2],
    ) {
        let Some(diagnostics) = self.diagnostics.as_ref() else {
            return;
        };
        let mut reported = self
            .reported
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !reported.insert((message.to_string(), pid)) {
            return;
        }
        let mut event_fields = BTreeMap::new();
        event_fields.insert("pid".into(), pid.0.to_string());
        for (key, value) in fields {
            event_fields.insert(key.into(), value.into());
        }
        diagnostics.report(DiagnosticEvent::new(
            level,
            message,
            event_fields,
            BTreeMap::new(),
        ));
    }
}

static INSTALLED: OnceLock<EnhancedUiReporter> = OnceLock::new();

/// Install the daemon's `desktop` diagnostic sink for the production path.
///
/// Only the first install counts: the sink is a property of the process
/// (every later read shares it), and a second caller — a snapshot worker, a
/// test fixture — must not redirect diagnostics the composition root already
/// wired.
pub(crate) fn install(diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>) {
    let _ = INSTALLED.set(EnhancedUiReporter::new(Some(diagnostics)));
}

/// The installed reporter, if the composition root wired one.
pub(crate) fn installed() -> Option<&'static EnhancedUiReporter> {
    INSTALLED.get()
}

#[cfg(test)]
mod tests {
    use super::{
        ENHANCED_UI_RESTORE_FAILED_MESSAGE, ENHANCED_UI_UNWRITABLE_MESSAGE, EnhancedUiReporter,
    };
    use crate::accessibility::tests::support::RecordedSink;
    use slat_platform_api::legacy::{DiagnosticLevel, ProcessId};
    use std::sync::Arc;

    /// The bounded line is per application: every later write repeats the
    /// probe's conclusion, so the fact is recorded once, not per write.
    #[test]
    fn an_unwritable_enhanced_ui_is_reported_once_per_application() {
        let sink = Arc::new(RecordedSink::default());
        let reporter = EnhancedUiReporter::new(Some(Arc::clone(&sink) as _));

        reporter.report_unwritable(ProcessId(90_001), "not implemented");
        reporter.report_unwritable(ProcessId(90_001), "not implemented");
        reporter.report_unwritable(ProcessId(90_002), "not implemented");

        assert_eq!(
            sink.lines(ENHANCED_UI_UNWRITABLE_MESSAGE),
            vec![
                (DiagnosticLevel::Notice, "90001".into()),
                (DiagnosticLevel::Notice, "90002".into()),
            ],
            "one line per application"
        );
    }

    #[test]
    fn a_refused_restore_is_one_error_per_application() {
        let sink = Arc::new(RecordedSink::default());
        let reporter = EnhancedUiReporter::new(Some(Arc::clone(&sink) as _));

        reporter.report_restore_failed(ProcessId(90_010), "-25208");
        reporter.report_restore_failed(ProcessId(90_010), "-25208");

        assert_eq!(
            sink.lines(ENHANCED_UI_RESTORE_FAILED_MESSAGE),
            vec![(DiagnosticLevel::Error, "90010".into())]
        );
    }

    /// A host with no sink has no log to write to, so the probe stays silent
    /// instead of panicking.
    #[test]
    fn without_a_sink_nothing_is_reported() {
        let reporter = EnhancedUiReporter::new(None);
        reporter.report_unwritable(ProcessId(90_003), "not implemented");
        reporter.report_restore_failed(ProcessId(90_003), "not implemented");
    }
}
