//! Compatibility re-exports: capability ports live in `slat-platform-api`.

pub use slat_platform_api::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    DisplayAndSpaceReading, FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts,
    PermissionReading, PermissionStatus, PointerReading, PointerWriting, Reach, ReadError,
    RecentWindowSnapshot, SpaceSwitching, WindowControlState, WindowFact, WindowFactAge,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting,
    WriteAxes, WriteIntent, WriteKind,
};
