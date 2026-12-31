use slat_platform_api::legacy::ProcessId;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long an application whose Accessibility read timed out is left alone.
///
/// A single unresponsive process otherwise costs one full messaging timeout in
/// every generation. Real-machine measurement on 2026-11-25: one system XPC
/// service that never answers `AXHidden` or `AXWindows` made every generation
/// take 1.1 s while the other 48 applications together took ~35 ms.
const UNRESPONSIVE_BASE_COOLDOWN: Duration = Duration::from_secs(1);
pub(in crate::window_snapshot) const UNRESPONSIVE_MAX_COOLDOWN: Duration = Duration::from_secs(60);

/// Total time one capture generation may spend, inventory included.
///
/// Every application is read in turn on the snapshot worker, so one process
/// that never answers `AXWindows` holds the whole generation — and with it the
/// reconcile gate — for its messaging timeout. Real-machine measurement on
/// 2026-11-25: `CursorUIViewService` (251 WindowServer windows, none on-screen)
/// made every generation take 1.1 s while the other 48 applications together
/// took ~35 ms. The budget bounds that generation instead of letting one
/// application decide how long the gate stays closed.
///
/// The WindowServer inventory read is charged to the same budget even though it
/// cannot be interrupted (one synchronous `CGWindowListCopyWindowInfo` call):
/// it is part of what the gate waits on, so a slow inventory leaves less time
/// for the applications rather than being invisible to the budget.
pub(in crate::window_snapshot) const SNAPSHOT_GENERATION_BUDGET: Duration =
    Duration::from_millis(250);

/// Total Accessibility time one application may spend inside a generation.
///
/// The deadline is fixed when the application's first read starts, so
/// `AXHidden`, `AXWindows` and its window fact reads all draw from one slice.
/// Real-machine measurement on 2026-11-26: a responsive application costs
/// 12–27 ms, while `CursorUIViewService` answered neither attribute; without a
/// per-application ceiling one pid spent 117–219 ms of a 250 ms generation.
/// When the slice is gone the application's remaining reads are abandoned and
/// the generation moves on to the next one.
pub(in crate::window_snapshot) const SNAPSHOT_PID_BUDGET: Duration = Duration::from_millis(100);

/// Where a generation's remaining time is measured from.
#[derive(Debug, Clone, Copy)]
pub(in crate::window_snapshot) struct GenerationBudget {
    deadline: Instant,
}

impl GenerationBudget {
    pub(in crate::window_snapshot) fn new(now: Instant) -> Self {
        Self {
            deadline: now + SNAPSHOT_GENERATION_BUDGET,
        }
    }

    pub(in crate::window_snapshot) fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    pub(in crate::window_snapshot) fn expired(&self, now: Instant) -> bool {
        now >= self.deadline
    }
}

/// One application's slice inside a generation.
///
/// The deadline is fixed at the application's first read and never extended,
/// so a process cannot spend one slow attribute and then start a fresh timeout
/// for the next one. Every read takes the smaller of this slice's remaining
/// time and the generation's remaining time, so a late application cannot push
/// the generation past its deadline either.
#[derive(Debug, Clone, Copy)]
pub(in crate::window_snapshot) struct PidBudget {
    deadline: Instant,
}

impl PidBudget {
    pub(in crate::window_snapshot) fn new(now: Instant, generation: GenerationBudget) -> Self {
        Self {
            deadline: now + generation.remaining(now).min(SNAPSHOT_PID_BUDGET),
        }
    }

    pub(in crate::window_snapshot) fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    pub(in crate::window_snapshot) fn exhausted(&self, now: Instant) -> bool {
        now >= self.deadline
    }
}

/// The timeout one read may use: the smaller of the application's slice and
/// the generation's remaining time.
pub(in crate::window_snapshot) fn read_timeout(
    pid: PidBudget,
    generation: GenerationBudget,
    now: Instant,
) -> Duration {
    pid.remaining(now).min(generation.remaining(now))
}

/// Whether a timed-out read actually waited out the slice it was given.
///
/// Accessibility reports `kAXErrorCannotComplete` almost immediately for some
/// processes; those must stay on the normal retry path. A read only counts as
/// evidence of an unresponsive process when it used the whole timeout it was
/// handed.
pub(in crate::window_snapshot) fn waited_out_its_slice(waited: Duration, handed: Duration) -> bool {
    !handed.is_zero() && waited >= handed
}

/// Slow `AXWindows` timeouts in a row before an application is left alone.
///
/// One missed read is not evidence of an unresponsive process: an application
/// that is busy minimizing or launching can miss a single round trip and then
/// answer normally. The cooldown starts only when the *next* attempt times out
/// as well, which is what a process that never answers does.
const UNRESPONSIVE_TIMEOUT_STREAK: u32 = 2;

/// Cooldown after `consecutive_timeouts` failed reads, doubling to a bound.
///
/// The first cooldown is short on purpose: an application that is busy for two
/// reads and then answers again must not lose five seconds of freshness. A
/// process that keeps missing doubles to one probe per minute, so the cost of a
/// permanently unresponsive one stays negligible. Recovery is immediate on the
/// first successful read.
pub(in crate::window_snapshot) fn unresponsive_cooldown(consecutive_timeouts: u32) -> Duration {
    let doublings = consecutive_timeouts.saturating_sub(1).min(6);
    (UNRESPONSIVE_BASE_COOLDOWN * (1 << doublings)).min(UNRESPONSIVE_MAX_COOLDOWN)
}

#[derive(Debug, Clone, Copy)]
struct ResponsivenessEntry {
    consecutive_timeouts: u32,
    probe_after: Instant,
    /// Whether any `AXWindows` read of this application ever returned a window
    /// element in this session.
    ever_enumerated: bool,
    /// Skipped without a read until one of its real windows is on-screen.
    dormant: bool,
}

/// Applications whose Accessibility reads timed out recently.
///
/// This is not a cache of facts: it only decides when the next *attempt* is
/// worth its messaging timeout. A skipped application keeps its retained facts
/// and is reported as an enumeration gap, so a reader still learns that its
/// facts are old (ADR-0032's "a failed read is a missing fact").
///
/// It also remembers the applications that are not worth reading at all: a
/// process that has never answered `AXWindows`, has never enumerated a window
/// element, and whose WindowServer windows are all off-screen. `AXWindows`
/// only lists windows on the displayed Spaces, so such a read cannot return a
/// layout-writable window. The application becomes *dormant*: skipped without
/// an Accessibility round trip until the inventory shows one of its real
/// windows on-screen, which is the only event that makes the read meaningful.
#[derive(Debug, Default)]
pub(in crate::window_snapshot) struct ApplicationResponsiveness {
    entries: HashMap<ProcessId, ResponsivenessEntry>,
}

impl ApplicationResponsiveness {
    pub(in crate::window_snapshot) fn may_read(&self, pid: ProcessId, now: Instant) -> bool {
        self.entries
            .get(&pid)
            .is_none_or(|entry| entry.probe_after <= now)
    }

    pub(in crate::window_snapshot) fn is_dormant(&self, pid: ProcessId) -> bool {
        self.entries.get(&pid).is_some_and(|entry| entry.dormant)
    }

    /// Wake a dormant application when one of its windows becomes on-screen.
    ///
    /// The wake is also an immediate probe: the cooldown's only justification
    /// was that reading the application was structurally useless, and that
    /// premise just changed.
    pub(in crate::window_snapshot) fn wake_if_visible(
        &mut self,
        pid: ProcessId,
        on_screen_windows: usize,
        now: Instant,
    ) {
        if on_screen_windows == 0 {
            return;
        }
        if let Some(entry) = self.entries.get_mut(&pid)
            && entry.dormant
        {
            entry.dormant = false;
            entry.probe_after = now;
        }
    }

    pub(in crate::window_snapshot) fn record_timeout(
        &mut self,
        pid: ProcessId,
        now: Instant,
        on_screen_windows: usize,
    ) {
        let entry = self.entries.entry(pid).or_insert(ResponsivenessEntry {
            consecutive_timeouts: 0,
            probe_after: now,
            ever_enumerated: false,
            dormant: false,
        });
        entry.consecutive_timeouts = entry.consecutive_timeouts.saturating_add(1);
        // A process that has never yielded a window element while none of its
        // real windows is on-screen has nothing this read could return. Only
        // Accessibility could prove otherwise, and it just timed out.
        if on_screen_windows == 0 && !entry.ever_enumerated {
            entry.dormant = true;
        }
        if entry.consecutive_timeouts >= UNRESPONSIVE_TIMEOUT_STREAK {
            // The first strike only makes the next attempt happen now.
            entry.probe_after = now
                + unresponsive_cooldown(
                    entry.consecutive_timeouts - UNRESPONSIVE_TIMEOUT_STREAK + 1,
                );
        }
    }

    /// Remember that a read answered, and how many window elements it returned.
    ///
    /// The entry is kept rather than removed so a later timeout still knows
    /// whether the application has ever enumerated a window.
    pub(in crate::window_snapshot) fn record_success(
        &mut self,
        pid: ProcessId,
        enumerated_windows: usize,
        now: Instant,
    ) {
        let entry = self.entries.entry(pid).or_insert(ResponsivenessEntry {
            consecutive_timeouts: 0,
            probe_after: now,
            ever_enumerated: false,
            dormant: false,
        });
        entry.consecutive_timeouts = 0;
        entry.dormant = false;
        entry.probe_after = now;
        entry.ever_enumerated |= enumerated_windows > 0;
    }

    /// Forget applications that left the session so the map cannot grow.
    pub(in crate::window_snapshot) fn retain(&mut self, pids: &HashSet<ProcessId>) {
        self.entries.retain(|pid, _| pids.contains(pid));
    }
}
