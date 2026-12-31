use crate::legacy::{LogicalWindowId, ProcessId, Size};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const RESCUE_SIZE: Size = Size::new(600.0, 400.0);
pub const RESTORE_SIZE: Size = Size::new(700.0, 500.0);
pub const RESTORE_ATTEMPTS: usize = 3;
pub const RESTORE_SETTLE: Duration = Duration::from_millis(300);
/// Bounded retries for the inventory read when the shared snapshot was
/// invalidated underneath it. Each retry waits for a fresh generation.
pub const RESTORE_ENUMERATION_ATTEMPTS: usize = 3;
/// Wall-clock ceiling for one parallel restore pass. Applications run
/// concurrently, so this bounds shutdown even when several of them are slow;
/// a group past the deadline counts its remaining windows as unrestored.
pub const RESTORE_DEADLINE: Duration = Duration::from_secs(10);
/// Upper bound on applications restored at the same time.
pub const RESTORE_MAX_PARALLEL_APPS: usize = 8;

/// Counts from one orphan-rescue pass. `offscreen` is the number of writes
/// attempted; `moved` is the number that were observed on a visible display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RescueOutcome {
    pub scanned: usize,
    pub readable: usize,
    pub offscreen: usize,
    pub moved: usize,
}

impl RescueOutcome {
    pub const fn new(scanned: usize, readable: usize, offscreen: usize, moved: usize) -> Self {
        Self {
            scanned,
            readable,
            offscreen,
            moved,
        }
    }

    pub const fn unreadable(self) -> usize {
        self.scanned.saturating_sub(self.readable)
    }

    pub const fn refused(self) -> usize {
        self.offscreen.saturating_sub(self.moved)
    }
}

/// User-facing rescue result. The CLI uses both halves: `is_failure` chooses
/// the exit code and `message` is the only text printed for a successful RPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RescueSummary {
    pub message: String,
    pub is_failure: bool,
}

impl RescueSummary {
    pub fn describe(outcome: RescueOutcome) -> Self {
        if outcome.offscreen > 0 && outcome.moved < outcome.offscreen {
            return Self {
                message: format!(
                    concat!(
                        "⚠️ Rescue incomplete: moved {} of {}, {} refused ",
                        "(see `log show --predicate 'subsystem == \"com.slat\"'`)"
                    ),
                    outcome.moved,
                    outcome.offscreen,
                    outcome.refused(),
                ),
                is_failure: true,
            };
        }
        if outcome.offscreen == 0 && outcome.unreadable() > 0 {
            return Self {
                message: format!(
                    concat!(
                        "⚠️ Rescue could not verify any window: {} of {} windows could not be ",
                        "read (Accessibility may be pointing at another Space). Nothing was moved."
                    ),
                    outcome.unreadable(),
                    outcome.scanned,
                ),
                is_failure: true,
            };
        }
        if outcome.offscreen == 0 {
            return Self {
                message: "Nothing to rescue: no window was parked offscreen.".into(),
                is_failure: false,
            };
        }
        Self {
            message: format!(
                "✅ Rescued all offscreen parked windows to visible screen area. Moved {} window(s).",
                outcome.moved
            ),
            is_failure: false,
        }
    }
}

/// One application's restore work.
///
/// `pid` is `None` when the inventory could not name the window's owner; such
/// windows cannot be grouped safely, so they run in their own group and their
/// sequence stays serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreGroup {
    pub pid: Option<ProcessId>,
    pub windows: Vec<LogicalWindowId>,
}

/// Splits restore candidates into one ordered group per application.
///
/// Accessibility requests are answered by the target application's main
/// thread. Two windows of the same application therefore serialize no matter
/// how many threads issue them, while two applications proceed independently.
/// Windows inside a group keep ascending window-id order (the sequential
/// order); groups are ordered by pid so the plan is deterministic, with the
/// ungroupable windows last so they cannot delay a real application.
pub fn group_windows_by_pid(
    windows: impl IntoIterator<Item = (LogicalWindowId, Option<ProcessId>)>,
) -> Vec<RestoreGroup> {
    let mut by_pid: BTreeMap<Option<ProcessId>, BTreeSet<LogicalWindowId>> = BTreeMap::new();
    for (window_id, pid) in windows {
        by_pid.entry(pid).or_default().insert(window_id);
    }
    let mut groups = by_pid
        .into_iter()
        .map(|(pid, windows)| RestoreGroup {
            pid,
            windows: windows.into_iter().collect(),
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| (group.pid.is_none(), group.pid));
    groups
}
