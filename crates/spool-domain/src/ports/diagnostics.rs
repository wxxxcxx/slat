use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticLevel {
    Fault,
    Error,
    Notice,
    Info,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCategory {
    Engine,
    Desktop,
    Capture,
    Ipc,
    Diagnostics,
    StandinSpace,
}

impl DiagnosticCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Desktop => "desktop",
            Self::Capture => "capture",
            Self::Ipc => "ipc",
            Self::Diagnostics => "diagnostics",
            Self::StandinSpace => "standin-space",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticEvent {
    pub level: DiagnosticLevel,
    pub message: String,
    pub fields: BTreeMap<String, String>,
    pub private_fields: BTreeMap<String, String>,
}

impl DiagnosticEvent {
    pub fn new(
        level: DiagnosticLevel,
        message: impl Into<String>,
        fields: BTreeMap<String, String>,
        private_fields: BTreeMap<String, String>,
    ) -> Self {
        Self {
            level,
            message: message.into(),
            fields,
            private_fields,
        }
    }
}

pub trait DiagnosticsReporting {
    fn category(&self) -> DiagnosticCategory {
        DiagnosticCategory::Diagnostics
    }
    fn is_enabled(&self, level: DiagnosticLevel) -> bool;
    fn report(&self, event: DiagnosticEvent);
}
