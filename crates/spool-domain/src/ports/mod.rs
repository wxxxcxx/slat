//! Capability ports for read-only desktop facts.

mod diagnostics;
mod read;
#[cfg(test)]
mod tests;
mod types;
mod write;

pub use diagnostics::{DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting};
pub use read::{DisplayAndSpaceReading, PermissionReading, PointerReading, WindowReading};
pub use types::{
    FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts, PermissionStatus, ReadError,
    RecentWindowSnapshot, WindowControlState, WindowFact, WindowFactAge, WindowWriteError,
};
pub use write::{
    PointerWriting, Reach, SpaceSwitching, WindowSpaceMoveOutcome, WindowSpaceMoving,
    WindowWriting, WriteAxes, WriteIntent, WriteKind,
};
