use serde_json::{Value, json};
use slat_platform_api::legacy::{DiagnosticEvent, DiagnosticsReporting};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "engine-v1";

#[derive(Debug, Clone)]
pub(crate) struct FileDiagnostics {
    path: PathBuf,
    category: slat_platform_api::legacy::DiagnosticCategory,
}

impl FileDiagnostics {
    pub(crate) fn new(
        path: impl Into<PathBuf>,
        category: slat_platform_api::legacy::DiagnosticCategory,
    ) -> Self {
        Self {
            path: path.into(),
            category,
        }
    }
}

impl DiagnosticsReporting for FileDiagnostics {
    fn category(&self) -> slat_platform_api::legacy::DiagnosticCategory {
        self.category
    }

    fn is_enabled(&self, level: slat_platform_api::legacy::DiagnosticLevel) -> bool {
        level != slat_platform_api::legacy::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        let entry = json!({
            "ts": format!("{:.6}", unix_time()),
            "schema": SCHEMA,
            "subsystem": "com.slat",
            "category": self.category.as_str(),
            "stage": "diagnostic",
            "level": format!("{:?}", event.level).to_ascii_lowercase(),
            "message": event.message,
            "fields": event.fields,
            "privateFieldCount": event.private_fields.len(),
        });
        append_json_line(&self.path, &entry);
    }
}

fn append_json_line(path: &Path, value: &Value) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut line = serde_json::to_vec(value).unwrap_or_default();
        line.push(b'\n');
        let _ = file.write_all(&line);
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::FileDiagnostics;
    use slat_platform_api::legacy::{
        DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    };
    use std::collections::BTreeMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn layered_diagnostics_write_subsystem_and_category() {
        let path = std::env::temp_dir().join(format!(
            "slat-diagnostics-{}-{}.log",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let diagnostics = FileDiagnostics::new(&path, DiagnosticCategory::Capture);
        assert_eq!(diagnostics.category(), DiagnosticCategory::Capture);
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "capture failed",
            BTreeMap::new(),
            BTreeMap::new(),
        ));
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(path);
        assert!(text.contains(r#""subsystem":"com.slat""#));
        assert!(text.contains(r#""category":"capture""#));
    }

    #[test]
    fn standin_space_diagnostics_use_their_own_category() {
        let path = std::env::temp_dir().join(format!(
            "slat-standin-space-diagnostics-{}-{}.log",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let diagnostics = FileDiagnostics::new(&path, DiagnosticCategory::StandinSpace);
        assert_eq!(diagnostics.category(), DiagnosticCategory::StandinSpace);
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "stand-in Space mismatch detected",
            BTreeMap::new(),
            BTreeMap::new(),
        ));
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(path);
        assert!(text.contains(r#""category":"standin-space""#));
        assert!(!text.contains(r#""category":"engine""#));
    }
}
