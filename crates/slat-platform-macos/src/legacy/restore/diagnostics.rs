use crate::legacy::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId,
    ReadError, Rect, SpaceId,
};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Per-worker diagnostic buffer.
///
/// The real sink may be shared by several workers, so nothing is written
/// through it until the workers joined. `is_enabled` still asks the real sink,
/// so a level the sink would drop is not buffered as if it were reported.
pub(super) struct CollectingDiagnostics<'a> {
    sink: &'a (dyn DiagnosticsReporting + Sync),
    events: RefCell<Vec<DiagnosticEvent>>,
}

impl<'a> CollectingDiagnostics<'a> {
    pub(super) fn new(sink: &'a (dyn DiagnosticsReporting + Sync)) -> Self {
        Self {
            sink,
            events: RefCell::new(Vec::new()),
        }
    }

    pub(super) fn into_events(self) -> Vec<DiagnosticEvent> {
        self.events.into_inner()
    }
}

impl DiagnosticsReporting for CollectingDiagnostics<'_> {
    fn category(&self) -> DiagnosticCategory {
        self.sink.category()
    }

    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        self.sink.is_enabled(level)
    }

    fn report(&self, event: DiagnosticEvent) {
        self.events.borrow_mut().push(event);
    }
}

pub(super) fn report_global_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    error: ReadError,
) {
    let mut fields = BTreeMap::new();
    fields.insert("reason".into(), error.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        BTreeMap::new(),
    ));
}

pub(super) fn report_window_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: LogicalWindowId,
    reason: String,
    title: Option<&str>,
) {
    report_window_failure(diagnostics, message, window_id, reason, title, &[]);
}

/// [`report_window_error`] at an explicit level, for a deliberate skip that
/// is information rather than a failure.
pub(super) fn report_window_event(
    diagnostics: &dyn DiagnosticsReporting,
    level: DiagnosticLevel,
    message: &str,
    window_id: LogicalWindowId,
    reason: String,
    title: Option<&str>,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("reason".into(), reason);
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(level, message, fields, private_fields));
}

/// [`report_window_error`] with the window's live Space membership attached.
///
/// A failed restore of a background-Space window is only actionable if the
/// diagnostic names the Space the window belongs to: the window id alone does
/// not say which Space's display must be inspected on the real machine.
pub(super) fn report_window_failure(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: LogicalWindowId,
    reason: String,
    title: Option<&str>,
    spaces: &[SpaceId],
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("reason".into(), reason);
    if !spaces.is_empty() {
        fields.insert(
            "spaces".into(),
            spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        private_fields,
    ));
}

pub(super) fn describe_rect(rect: Rect) -> String {
    format!(
        "({:.0},{:.0}) {:.0}x{:.0}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}
