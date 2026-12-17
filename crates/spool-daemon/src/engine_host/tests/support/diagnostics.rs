use super::*;
use spool_domain::LogicalWindowId;

impl Default for TestDiagnostics {
    fn default() -> Self {
        Self(Rc::default(), spool_domain::DiagnosticCategory::Diagnostics)
    }
}

impl TestDiagnostics {
    pub(crate) fn with_category(category: spool_domain::DiagnosticCategory) -> Self {
        Self(Rc::default(), category)
    }
}

impl DiagnosticsReporting for TestDiagnostics {
    fn category(&self) -> spool_domain::DiagnosticCategory {
        self.1
    }

    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.borrow_mut().push(event);
    }
}

#[derive(Default)]
pub(crate) struct TestStandIns {
    pub(crate) stand_in: Option<(LogicalWindowId, Rect)>,
    pub(crate) presented: Rc<RefCell<BTreeMap<LogicalWindowId, Rect>>>,
}
