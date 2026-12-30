//! Desired-state ledger for managed windows (semantic adapter layer).
//!
//! Records each managed window's platform-confirmed settled frame and
//! visibility, replacing time-windowed `EchoLedger` suppression with
//! state-based polling diff against WindowServer `cg_bounds`.
//!
//! Rules:
//! - Entries are updated when [`slat_platform::WriteSettlementConfirmer`]
//!   reports a settled outcome (`Landed` / `Clamped` / `Stable`), superseded by
//!   new writes, and never expire on a timer.
//! - `Unstable` suspends diff for that window until two consecutive polls
//!   observe the same frame, then resumes with that settled frame.
//! - Three managed window classes:
//!   - [`DesiredWindowKind::Tiled`]: drift triggers geometry dirty.
//!   - [`DesiredWindowKind::Parked`]: tracks the actual parked/proxy frame;
//!     drift triggers geometry dirty.
//!   - [`DesiredWindowKind::Floating`]: external user moves are accepted and
//!     update the desired frame without triggering a tiling pullback.
//! - Slat's own process windows never enter the ledger.

mod host;

use slat_domain::{ProcessId, Rect, WindowId, rectangles_within_tolerance};
use slat_platform::WriteOutcome;
use std::collections::{BTreeMap, BTreeSet};

/// Classification of a managed window in the desired-state ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) enum DesiredWindowKind {
    Tiled,
    Parked,
    Floating,
}

/// Platform-confirmed desired state for one managed window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct DesiredEntry {
    pub(in crate::engine_host) frame: Rect,
    pub(in crate::engine_host) visible: bool,
    pub(in crate::engine_host) kind: DesiredWindowKind,
    pub(in crate::engine_host) last_outcome: &'static str,
    /// When a write ended as [`WriteOutcome::Unstable`], diff is suspended
    /// until two consecutive polls observe the same frame.
    pub(in crate::engine_host) suspended_unstable: Option<Rect>,
}

/// Result of comparing one window's WindowServer `cg_bounds` against the
/// desired-state ledger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) enum DesiredDiff {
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
    /// Tiled or parked window drifted from its confirmed desired frame.
    Drifted {
        expected: Rect,
        observed: Rect,
        last_outcome: &'static str,
    },
}

/// Per-window desired-state ledger owned by `EngineHost`.
#[derive(Debug)]
pub(in crate::engine_host) struct DesiredStateLedger {
    own_pid: ProcessId,
    entries: BTreeMap<WindowId, DesiredEntry>,
    pending_kinds: BTreeMap<WindowId, DesiredWindowKind>,
}

impl DesiredStateLedger {
    pub(in crate::engine_host) fn new(own_pid: ProcessId) -> Self {
        Self {
            own_pid,
            entries: BTreeMap::new(),
            pending_kinds: BTreeMap::new(),
        }
    }

    pub(in crate::engine_host) fn is_own_process(&self, pid: ProcessId) -> bool {
        pid == self.own_pid
    }

    /// Remember the class of a submitted write so when the confirmer finishes
    /// we record the settled entry with the right visibility and diff semantics.
    pub(in crate::engine_host) fn note_pending_kind(
        &mut self,
        window_id: WindowId,
        pid: Option<ProcessId>,
        kind: DesiredWindowKind,
    ) {
        if pid.is_some_and(|p| self.is_own_process(p)) {
            return;
        }
        self.pending_kinds.insert(window_id, kind);
    }

    /// Record a platform-confirmed write outcome into the ledger.
    pub(in crate::engine_host) fn record_settled(
        &mut self,
        window_id: WindowId,
        outcome: WriteOutcome,
        fallback_kind: DesiredWindowKind,
    ) {
        let kind = self
            .pending_kinds
            .remove(&window_id)
            .or_else(|| self.entries.get(&window_id).map(|entry| entry.kind))
            .unwrap_or(fallback_kind);
        let visible = kind != DesiredWindowKind::Parked;
        match outcome {
            WriteOutcome::Landed(frame)
            | WriteOutcome::Clamped(frame)
            | WriteOutcome::Stable(frame) => {
                self.entries.insert(
                    window_id,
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
                    .entry(window_id)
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
    pub(in crate::engine_host) fn seed_if_absent(
        &mut self,
        window_id: WindowId,
        pid: ProcessId,
        frame: Rect,
        kind: DesiredWindowKind,
    ) {
        if self.is_own_process(pid) {
            return;
        }
        let visible = kind != DesiredWindowKind::Parked;
        self.entries
            .entry(window_id)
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

    pub(in crate::engine_host) fn forget(&mut self, window_id: WindowId) {
        self.entries.remove(&window_id);
        self.pending_kinds.remove(&window_id);
    }

    pub(in crate::engine_host) fn retain_surfaces(&mut self, active: &BTreeSet<WindowId>) {
        self.entries.retain(|id, _| active.contains(id));
        self.pending_kinds.retain(|id, _| active.contains(id));
    }

    pub(in crate::engine_host) fn entry(&self, window_id: WindowId) -> Option<&DesiredEntry> {
        self.entries.get(&window_id)
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Compare one window's WindowServer `cg_bounds` against the desired
    /// entry.
    pub(in crate::engine_host) fn diff_window(
        &mut self,
        window_id: WindowId,
        observed: Rect,
        is_pending: bool,
    ) -> DesiredDiff {
        if is_pending {
            return DesiredDiff::SkippedPending;
        }
        let Some(entry) = self.entries.get_mut(&window_id) else {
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
            return DesiredDiff::Matched;
        }
        if entry.kind == DesiredWindowKind::Floating {
            let previous = entry.frame;
            entry.frame = observed;
            return DesiredDiff::FloatingAccepted { previous, observed };
        }
        DesiredDiff::Drifted {
            expected: entry.frame,
            observed,
            last_outcome: entry.last_outcome,
        }
    }
}

/// Shadow-run counters comparing polling diff against `EchoLedger` verdicts
/// during Step 1 (before unsubscribing AX geometry notifications).
#[derive(Debug, Default)]
pub(in crate::engine_host) struct ShadowDiffStats {
    pub(in crate::engine_host) poll_drifts: u64,
    pub(in crate::engine_host) poll_drifts_by_outcome: BTreeMap<&'static str, u64>,
    pub(in crate::engine_host) echo_not_an_echo: u64,
    pub(in crate::engine_host) echo_mismatched: u64,
    pub(in crate::engine_host) echo_absorbed: u64,
    pub(in crate::engine_host) disagreements: u64,
    pub(in crate::engine_host) settlements_by_outcome: BTreeMap<&'static str, u64>,
    pub(in crate::engine_host) max_settle_rounds: u32,
}

impl ShadowDiffStats {
    pub(in crate::engine_host) fn record_settlement(&mut self, outcome: WriteOutcome, rounds: u32) {
        *self
            .settlements_by_outcome
            .entry(outcome.label())
            .or_insert(0) += 1;
        self.max_settle_rounds = self.max_settle_rounds.max(rounds);
    }

    pub(in crate::engine_host) fn record_poll_drift(&mut self, outcome_label: &'static str) {
        self.poll_drifts = self.poll_drifts.saturating_add(1);
        *self
            .poll_drifts_by_outcome
            .entry(outcome_label)
            .or_insert(0) += 1;
    }

    pub(in crate::engine_host) fn record_disagreement(&mut self) -> bool {
        self.disagreements = self.disagreements.saturating_add(1);
        // Sample first 10 disagreements, then every 25th to avoid log flooding.
        self.disagreements <= 10 || self.disagreements.is_multiple_of(25)
    }
}
