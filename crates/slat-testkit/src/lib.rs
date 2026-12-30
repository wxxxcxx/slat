#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Reusable deterministic ports and scripted desktop scenarios for Slat tests.

#![forbid(unsafe_code)]

mod desktop;
mod observers;
mod platform;
mod scenario;
#[cfg(test)]
mod tests;
mod writer;

pub use desktop::{ScriptedDesktop, ScriptedDesktopState};
pub use observers::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, FakeWindowObserver, RecordingDiagnostics,
};
pub use platform::{FakePlatform, FakePresentation};
pub use scenario::{ParityHarness, ScriptedScenario, assert_parity};
pub use writer::{ScriptedWindowWriter, ScriptedWrite, ScriptedWriteKind};
