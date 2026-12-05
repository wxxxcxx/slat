//! Rescue and graceful-restore policy shared by the daemon and system probe.

mod core;
mod diagnostics;
mod geometry;
mod parallel;
mod service;
mod standalone;
#[cfg(test)]
mod tests;
mod types;

pub use geometry::{centered, frame_is_visible, is_offscreen, reanchored_park_frame};
pub use parallel::ParallelRestoreService;
pub use service::RestoreService;
pub use types::{
    RESCUE_SIZE, RESTORE_ATTEMPTS, RESTORE_DEADLINE, RESTORE_ENUMERATION_ATTEMPTS,
    RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RESTORE_SIZE, RescueOutcome, RescueSummary,
    RestoreGroup, group_windows_by_pid,
};
