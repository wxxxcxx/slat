use crate::desktop::{ScriptedDesktop, ScriptedDesktopState};
use crate::observers::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, FakeWindowObserver, RecordingDiagnostics,
};
use crate::writer::ScriptedWindowWriter;
use slat_platform_api::DiagnosticCategory;

/// Deterministic world shared by port-level tests and RPC parity harnesses.
pub struct ScriptedScenario {
    pub desktop: ScriptedDesktop,
    pub writer: ScriptedWindowWriter,
    pub diagnostics: RecordingDiagnostics,
    pub events: FakeSystemEvents,
    pub pointer: FakePointerInput,
    pub stage_manager: FakeStageManager,
    pub observer: FakeWindowObserver,
}

impl Default for ScriptedScenario {
    fn default() -> Self {
        let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
        Self {
            writer: ScriptedWindowWriter::attached_to(desktop.clone()),
            desktop,
            diagnostics: RecordingDiagnostics::new(DiagnosticCategory::Engine),
            events: FakeSystemEvents::default(),
            pointer: FakePointerInput::default(),
            stage_manager: FakeStageManager::default(),
            observer: FakeWindowObserver::default(),
        }
    }
}

/// Minimal parity harness for comparing two independently produced outcomes.
pub struct ParityHarness;

impl ParityHarness {
    pub fn compare<T, F, G>(&self, left: F, right: G) -> Result<T, String>
    where
        T: PartialEq + std::fmt::Debug,
        F: FnOnce() -> T,
        G: FnOnce() -> T,
    {
        let left = left();
        let right = right();
        if left == right {
            Ok(left)
        } else {
            Err(format!("outcome mismatch: {left:?} != {right:?}"))
        }
    }
}

/// Compare two values without prescribing how either side is produced.
pub fn assert_parity<T: PartialEq + std::fmt::Debug>(left: &T, right: &T) {
    assert_eq!(left, right);
}
