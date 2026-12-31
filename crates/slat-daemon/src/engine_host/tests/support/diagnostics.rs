use super::*;
use slat_platform_api::legacy::LogicalWindowId;

impl Default for TestDiagnostics {
    fn default() -> Self {
        Self(
            Rc::default(),
            slat_platform_api::legacy::DiagnosticCategory::Diagnostics,
        )
    }
}

impl TestDiagnostics {
    pub(crate) fn with_category(category: slat_platform_api::legacy::DiagnosticCategory) -> Self {
        Self(Rc::default(), category)
    }
}

impl DiagnosticsReporting for TestDiagnostics {
    fn category(&self) -> slat_platform_api::legacy::DiagnosticCategory {
        self.1
    }

    fn is_enabled(&self, level: slat_platform_api::legacy::DiagnosticLevel) -> bool {
        level != slat_platform_api::legacy::DiagnosticLevel::Debug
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
