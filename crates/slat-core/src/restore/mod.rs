//! Rescue and graceful-restore pure geometry, constants, and result types.

mod geometry;
#[cfg(test)]
mod tests;
mod types;

pub use geometry::{centered, frame_is_visible, is_offscreen, reanchored_park_frame};
pub use types::{
    RESCUE_SIZE, RESTORE_ATTEMPTS, RESTORE_DEADLINE, RESTORE_ENUMERATION_ATTEMPTS,
    RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RESTORE_SIZE, RescueOutcome, RescueSummary,
    RestoreGroup, group_windows_by_pid,
};
