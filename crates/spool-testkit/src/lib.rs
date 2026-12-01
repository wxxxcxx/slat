#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Reusable deterministic ports and scripted desktop scenarios for Spool tests.

#![forbid(unsafe_code)]

mod desktop;
mod observers;
mod scenario;
#[cfg(test)]
mod tests;
mod writer;

pub use desktop::{ScriptedDesktop, ScriptedDesktopState};
pub use observers::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, FakeWindowObserver, RecordingDiagnostics,
};
pub use scenario::{ParityHarness, ScriptedScenario, assert_parity};
pub use writer::{ScriptedWindowWriter, ScriptedWrite, ScriptedWriteKind};
