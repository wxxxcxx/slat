//! Background CG/AX window snapshot shared by desktop readers.

mod budget;
mod cache;
mod capture;
#[cfg(test)]
mod tests;
mod types;

pub(crate) use cache::WindowSnapshotCache;
#[allow(unused_imports)]
pub(crate) use types::{
    EnumerationGapReason, FocusedWindowSnapshot, RecentFocusedWindow, RecentWindowFact,
};
pub(crate) use types::{InvalidationScope, WindowEnumerationGap, WindowSnapshot};

#[cfg(test)]
use crate::accessibility::AXWindowFacts;
#[cfg(test)]
use budget::{
    ApplicationResponsiveness, GenerationBudget, SNAPSHOT_GENERATION_BUDGET, SNAPSHOT_PID_BUDGET,
    UNRESPONSIVE_MAX_COOLDOWN, unresponsive_cooldown,
};
#[cfg(test)]
use cache::{SharedCache, SnapshotCacheState};
#[cfg(all(test, debug_assertions))]
use capture::{CAPTURE_STALL_ENV, system_probe_capture_stall};
#[cfg(test)]
use capture::{
    GenerationReads, SKIP_OFFSCREEN_AX_ENUMERATION, capture_generation, capture_with,
    enumeration_gap, focused_snapshot, on_screen_window_counts, real_window_counts,
    skips_ax_enumeration,
};
#[cfg(test)]
use types::RefreshRequest;
