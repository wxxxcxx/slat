//! Desired-state ledger for managed windows.
//!
//! Records each managed window's platform-confirmed settled frame and
//! visibility, replacing time-windowed echo suppression with state-based
//! polling diff against the platform's visible frame.
//!
//! Rules:
//! - Entries are updated when [`crate::WriteSettlementConfirmer`] reports a
//!   settled outcome (`Landed` / `Clamped` / `Stable`), superseded by new
//!   writes, and never expire on a timer.
//! - `Unstable` suspends diff for that window until two consecutive polls
//!   observe the same frame, then resumes with that settled frame.
//! - Managed window classes:
//!   - [`LedgerWindowKind::Tiled`]: drift triggers geometry dirty.
//!   - [`LedgerWindowKind::Parked`]: tracks the actual parked/proxy frame;
//!     drift triggers geometry dirty.
//!   - [`LedgerWindowKind::Floating`]: external user moves are accepted and
//!     update the desired frame without triggering a tiling pullback.
//! - Slat's own process windows never enter the ledger.
//!
//! Every key is an opaque [`PlatformWindow`]; the daemon's identity registry
//! is the only translator to logical window identity.

use crate::write_settlement::{WriteOutcome, rectangles_within_tolerance};
use slat_core::{ProcessId, Rect};
use slat_platform_api::PlatformWindow;
use std::collections::{BTreeMap, BTreeSet};

/// Classification of a managed window in the desired-state ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerWindowKind {
    Tiled,
    Parked,
    Floating,
}

/// Platform-confirmed desired state for one managed window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesiredEntry {
    pub frame: Rect,
    pub visible: bool,
    pub kind: LedgerWindowKind,
    pub last_outcome: &'static str,
    /// When a write ended as [`WriteOutcome::Unstable`], diff is suspended
    /// until two consecutive polls observe the same frame.
    pub suspended_unstable: Option<Rect>,
}

/// Result of comparing one window's observed frame against the desired-state
/// ledger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DesiredDiff {
    /// Window currently has an in-flight write in the settlement confirmer.
    SkippedPending,
    /// Window has no desired-state entry yet.
    Untracked,
    /// Window is suspended after an `Unstable` write and still moving.
    SkippedUnstable,
    /// A suspended `Unstable` window stabilized across two consecutive polls.
    ResumedStable { settled: Rect },
    /// Observed bounds match desired frame within `rectangles_within_tolerance`.
    Matched,
    /// Floating window moved/resized externally: new frame accepted into ledger.
    FloatingAccepted { previous: Rect, observed: Rect },
    /// Tiled or parked window drifted from its confirmed desired frame. Fires
    /// once for each new or changed deviation.
    Drifted {
        expected: Rect,
        observed: Rect,
        last_outcome: &'static str,
    },
    /// The same deviation already reported for this window is still present.
    /// Suppressed so a steady external offset never re-triggers per tick; the
    /// next changed sample, desired change or manual reconcile starts a new
    /// episode.
    DriftSuppressed { expected: Rect, observed: Rect },
}

/// Per-window desired-state ledger owned by the engine.
#[derive(Debug)]
pub struct DesiredStateLedger {
    own_pid: ProcessId,
    entries: BTreeMap<PlatformWindow, DesiredEntry>,
    pending_kinds: BTreeMap<PlatformWindow, LedgerWindowKind>,
    /// Last deviation already reported per window, so `Drifted` only fires on
    /// a new or changed deviation.
    reported_drifts: BTreeMap<PlatformWindow, Rect>,
}

impl DesiredStateLedger {
    pub fn new(own_pid: ProcessId) -> Self {
        Self {
            own_pid,
            entries: BTreeMap::new(),
            pending_kinds: BTreeMap::new(),
            reported_drifts: BTreeMap::new(),
        }
    }

    pub fn is_own_process(&self, pid: ProcessId) -> bool {
        pid == self.own_pid
    }

    /// Remember the class of a submitted write so when the confirmer finishes
    /// we record the settled entry with the right visibility and diff semantics.
    pub fn note_pending_kind(
        &mut self,
        window: PlatformWindow,
        pid: Option<ProcessId>,
        kind: LedgerWindowKind,
    ) {
        if pid.is_some_and(|p| self.is_own_process(p)) {
            return;
        }
        self.pending_kinds.insert(window, kind);
    }

    /// Record a platform-confirmed write outcome into the ledger.
    pub fn record_settled(
        &mut self,
        window: PlatformWindow,
        outcome: WriteOutcome,
        fallback_kind: LedgerWindowKind,
    ) {
        let kind = self
            .pending_kinds
            .remove(&window)
            .or_else(|| self.entries.get(&window).map(|entry| entry.kind))
            .unwrap_or(fallback_kind);
        let visible = kind != LedgerWindowKind::Parked;
        match outcome {
            WriteOutcome::Landed(frame)
            | WriteOutcome::Clamped(frame)
            | WriteOutcome::Stable(frame) => {
                self.entries.insert(
                    window,
                    DesiredEntry {
                        frame,
                        visible,
                        kind,
                        last_outcome: outcome.label(),
                        suspended_unstable: None,
                    },
                );
            }
            WriteOutcome::Unstable(observed) => {
                self.entries
                    .entry(window)
                    .and_modify(|entry| {
                        entry.kind = kind;
                        entry.visible = visible;
                        entry.last_outcome = outcome.label();
                        entry.suspended_unstable = Some(observed);
                    })
                    .or_insert(DesiredEntry {
                        frame: observed,
                        visible,
                        kind,
                        last_outcome: outcome.label(),
                        suspended_unstable: Some(observed),
                    });
            }
        }
    }

    /// Seed an observed frame for a managed window that did not require a
    /// write (e.g., already-aligned tiled window or newly adopted floating
    /// window). Does not overwrite an existing confirmed entry unless its
    /// classification changed.
    pub fn seed_if_absent(
        &mut self,
        window: PlatformWindow,
        pid: ProcessId,
        frame: Rect,
        kind: LedgerWindowKind,
    ) {
        if self.is_own_process(pid) {
            return;
        }
        let visible = kind != LedgerWindowKind::Parked;
        self.entries
            .entry(window)
            .and_modify(|entry| {
                if entry.kind != kind {
                    entry.kind = kind;
                    entry.visible = visible;
                    entry.frame = frame;
                    entry.suspended_unstable = None;
                }
            })
            .or_insert(DesiredEntry {
                frame,
                visible,
                kind,
                last_outcome: "seeded",
                suspended_unstable: None,
            });
    }

    pub fn forget(&mut self, window: PlatformWindow) {
        self.entries.remove(&window);
        self.pending_kinds.remove(&window);
        self.reported_drifts.remove(&window);
    }

    pub fn retain_windows(&mut self, active: &BTreeSet<PlatformWindow>) {
        self.entries.retain(|id, _| active.contains(id));
        self.pending_kinds.retain(|id, _| active.contains(id));
        self.reported_drifts.retain(|id, _| active.contains(id));
    }

    /// Let the next poll report a deviation for `window` even if it matches the
    /// last one (manual reconcile or a fresh desired target).
    pub fn clear_drift_suppression(&mut self, window: PlatformWindow) {
        self.reported_drifts.remove(&window);
    }

    /// Let every window report its next deviation (manual reconcile).
    pub fn clear_all_drift_suppressions(&mut self) {
        self.reported_drifts.clear();
    }

    pub fn entry(&self, window: PlatformWindow) -> Option<&DesiredEntry> {
        self.entries.get(&window)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn windows(&self) -> impl Iterator<Item = PlatformWindow> + '_ {
        self.entries.keys().copied()
    }

    /// Compare one window's observed frame against the desired entry.
    pub fn diff_window(
        &mut self,
        window: PlatformWindow,
        observed: Rect,
        is_pending: bool,
    ) -> DesiredDiff {
        if is_pending {
            return DesiredDiff::SkippedPending;
        }
        let Some(entry) = self.entries.get_mut(&window) else {
            return DesiredDiff::Untracked;
        };
        if let Some(prev_unstable) = entry.suspended_unstable {
            if rectangles_within_tolerance(prev_unstable, observed) {
                entry.frame = observed;
                entry.suspended_unstable = None;
                return DesiredDiff::ResumedStable { settled: observed };
            }
            entry.suspended_unstable = Some(observed);
            return DesiredDiff::SkippedUnstable;
        }
        if rectangles_within_tolerance(entry.frame, observed) {
            self.reported_drifts.remove(&window);
            return DesiredDiff::Matched;
        }
        if entry.kind == LedgerWindowKind::Floating {
            let previous = entry.frame;
            entry.frame = observed;
            self.reported_drifts.remove(&window);
            return DesiredDiff::FloatingAccepted { previous, observed };
        }
        let expected = entry.frame;
        let last_outcome = entry.last_outcome;
        if self
            .reported_drifts
            .get(&window)
            .is_some_and(|reported| rectangles_within_tolerance(*reported, observed))
        {
            return DesiredDiff::DriftSuppressed { expected, observed };
        }
        self.reported_drifts.insert(window, observed);
        DesiredDiff::Drifted {
            expected,
            observed,
            last_outcome,
        }
    }
}

/// Geometry diff and write-settlement counters.
#[derive(Debug, Default)]
pub struct ShadowDiffStats {
    pub poll_drifts: u64,
    pub poll_drifts_by_outcome: BTreeMap<&'static str, u64>,
    pub settlements_by_outcome: BTreeMap<&'static str, u64>,
    pub max_settle_rounds: u32,
    pub fast_path_skips: u64,
}

impl ShadowDiffStats {
    pub fn record_settlement(&mut self, outcome: WriteOutcome, rounds: u32) {
        *self
            .settlements_by_outcome
            .entry(outcome.label())
            .or_insert(0) += 1;
        self.max_settle_rounds = self.max_settle_rounds.max(rounds);
    }

    pub fn record_poll_drift(&mut self, outcome_label: &'static str) {
        self.poll_drifts = self.poll_drifts.saturating_add(1);
        *self
            .poll_drifts_by_outcome
            .entry(outcome_label)
            .or_insert(0) += 1;
    }
}
