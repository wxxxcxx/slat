//! Dirty marks, reconciliation gates, scheduler state, and loop-boundary ordering.

use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DirtyReason {
    Startup,
    WindowAppeared,
    WindowMoved,
    WindowResized,
    WindowMinimized,
    WindowRestored,
    WindowVanished,
    ApplicationActivated,
    ApplicationLaunched,
    ApplicationTerminated,
    ApplicationHidden,
    ApplicationUnhidden,
    SpaceChanged,
    DisplaysChanged,
    SessionWindowSetChanged,
    StageManagerChanged,
    ManualReconcile,
    /// A stand-in rebuild is still waiting for the per-tick rebuild budget.
    /// This is not a new timer: it only asks the next reconcile to consume the
    /// entries that the current pass could not present.
    StandinRebuildPending,
    /// A settled layout pass skipped at least one window because its live
    /// facts were unreadable. The skipped write is deferred, not dropped: the
    /// next reconcile re-reads the facts and writes the target once the
    /// snapshot is readable.
    LayoutFactsUnreadable,
    /// A reconcile could not read the membership facts of at least one
    /// Visible Space. Nothing was written for that Space; the next reconcile
    /// retries through the snapshot gate instead of treating the pass as
    /// complete.
    ReconcileFactsUnreadable,
    /// The system's focused window could not be read. The previous Focus
    /// Owner is kept (an unreadable fact is not evidence that focus moved),
    /// but the read is retried a bounded number of times before the engine
    /// waits for the next system event.
    FocusUnreadable,
    /// A stand-in control action's grace period ended (by matching facts or by
    /// timeout), so the next reconcile may lay the window out again.
    ControlActionGrace,
}

impl DirtyReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::WindowAppeared => "windowAppeared",
            Self::WindowMoved => "windowMoved",
            Self::WindowResized => "windowResized",
            Self::WindowMinimized => "windowMinimized",
            Self::WindowRestored => "windowRestored",
            Self::WindowVanished => "windowVanished",
            Self::ApplicationActivated => "applicationActivated",
            Self::ApplicationLaunched => "applicationLaunched",
            Self::ApplicationTerminated => "applicationTerminated",
            Self::ApplicationHidden => "applicationHidden",
            Self::ApplicationUnhidden => "applicationUnhidden",
            Self::SpaceChanged => "spaceChanged",
            Self::DisplaysChanged => "displaysChanged",
            Self::SessionWindowSetChanged => "sessionWindowSetChanged",
            Self::StageManagerChanged => "stageManagerChanged",
            Self::ManualReconcile => "manualReconcile",
            Self::StandinRebuildPending => "standinRebuildPending",
            Self::LayoutFactsUnreadable => "layoutFactsUnreadable",
            Self::ReconcileFactsUnreadable => "reconcileFactsUnreadable",
            Self::FocusUnreadable => "focusUnreadable",
            Self::ControlActionGrace => "controlActionGrace",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirtyMark {
    reasons: BTreeSet<DirtyReason>,
}

impl DirtyMark {
    fn insert(&mut self, reason: DirtyReason) {
        self.reasons.insert(reason);
    }

    pub fn contains(&self, reason: DirtyReason) -> bool {
        self.reasons.contains(&reason)
    }

    pub fn is_empty(&self) -> bool {
        self.reasons.is_empty()
    }

    pub fn reasons(&self) -> impl Iterator<Item = DirtyReason> + '_ {
        self.reasons.iter().copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReconcileGate {
    Settling,
    Dragging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualReconcileOutcome {
    Ran,
    Queued,
    Disabled,
    Paused,
    /// The pass ran but could not read membership facts, so it did not finish.
    /// The scheduler holds a retry mark and the next engine loop tries again.
    Retrying,
}

impl ManualReconcileOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Queued => "queued",
            Self::Disabled => "disabled",
            Self::Paused => "paused",
            Self::Retrying => "retrying",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileScheduler {
    dirty: DirtyMark,
    closed_gates: BTreeSet<ReconcileGate>,
    dirty_reason_counts: BTreeMap<DirtyReason, u64>,
}

impl Default for ReconcileScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl ReconcileScheduler {
    pub fn new() -> Self {
        Self {
            dirty: DirtyMark::default(),
            closed_gates: BTreeSet::new(),
            dirty_reason_counts: BTreeMap::new(),
        }
    }

    pub fn mark_dirty(&mut self, reason: DirtyReason) {
        self.dirty.insert(reason);
        *self.dirty_reason_counts.entry(reason).or_default() += 1;
    }

    pub fn set_gate(&mut self, gate: ReconcileGate, open: bool) {
        if open {
            self.closed_gates.remove(&gate);
        } else {
            self.closed_gates.insert(gate);
        }
    }

    pub fn gates_open(&self) -> bool {
        self.closed_gates.is_empty()
    }

    pub fn dirty_reason_counts(&self) -> &BTreeMap<DirtyReason, u64> {
        &self.dirty_reason_counts
    }

    /// Clears the mark before the caller executes the flush. Facts arriving
    /// while the caller runs insert into the now-empty mark and survive into
    /// the next tick.
    pub fn take_for_tick(&mut self) -> Option<DirtyMark> {
        if self.dirty.is_empty() || !self.gates_open() {
            return None;
        }
        Some(std::mem::take(&mut self.dirty))
    }

    /// Preserve a dirty mark without counting the reasons again while the
    /// caller waits for an external prerequisite such as a snapshot refresh.
    pub fn requeue_for_tick(&mut self, mark: DirtyMark) {
        for reason in mark.reasons() {
            self.dirty.insert(reason);
        }
    }

    pub fn request_manual(&mut self, is_tiling_enabled: bool) -> ManualReconcileOutcome {
        if !is_tiling_enabled {
            return ManualReconcileOutcome::Disabled;
        }
        if !self.gates_open() {
            self.mark_dirty(DirtyReason::ManualReconcile);
            return ManualReconcileOutcome::Queued;
        }
        self.dirty = DirtyMark::default();
        *self
            .dirty_reason_counts
            .entry(DirtyReason::ManualReconcile)
            .or_default() += 1;
        ManualReconcileOutcome::Ran
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStep {
    Layout,
    FocusCheck,
}

impl SyncStep {
    pub fn steps(membership_changed: bool) -> Vec<Self> {
        if membership_changed {
            vec![Self::Layout]
        } else {
            vec![Self::Layout, Self::FocusCheck]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DirtyReason, ManualReconcileOutcome, ReconcileGate, ReconcileScheduler, SyncStep};

    #[test]
    fn events_only_mark_dirty_until_flush() {
        let mut scheduler = ReconcileScheduler::new();
        assert!(scheduler.take_for_tick().is_none());

        scheduler.mark_dirty(DirtyReason::WindowMoved);
        scheduler.mark_dirty(DirtyReason::WindowMoved);
        let mark = scheduler.take_for_tick().expect("the first tick runs");
        assert!(mark.contains(DirtyReason::WindowMoved));
        assert!(
            scheduler.take_for_tick().is_none(),
            "duplicate facts coalesce"
        );
    }

    #[test]
    fn dirty_reason_counts_survive_flush_and_count_repeated_fact_churn() {
        let mut scheduler = ReconcileScheduler::new();
        scheduler.mark_dirty(DirtyReason::WindowAppeared);
        scheduler.mark_dirty(DirtyReason::WindowVanished);
        scheduler.mark_dirty(DirtyReason::WindowAppeared);
        let _ = scheduler.take_for_tick();

        scheduler.mark_dirty(DirtyReason::WindowAppeared);

        let counts = scheduler.dirty_reason_counts();
        assert_eq!(counts.get(&DirtyReason::WindowAppeared), Some(&3));
        assert_eq!(counts.get(&DirtyReason::WindowVanished), Some(&1));
    }

    #[test]
    fn closed_gates_keep_the_mark_until_both_open() {
        let mut scheduler = ReconcileScheduler::new();
        scheduler.set_gate(ReconcileGate::Settling, false);
        scheduler.set_gate(ReconcileGate::Dragging, false);
        scheduler.mark_dirty(DirtyReason::WindowResized);

        assert!(scheduler.take_for_tick().is_none());
        scheduler.set_gate(ReconcileGate::Settling, true);
        assert!(scheduler.take_for_tick().is_none());
        scheduler.set_gate(ReconcileGate::Dragging, true);
        assert!(
            scheduler
                .take_for_tick()
                .expect("tick after gates open")
                .contains(DirtyReason::WindowResized)
        );
    }

    #[test]
    fn manual_reconcile_returns_ran_queued_or_disabled_without_losing_marks() {
        let mut scheduler = ReconcileScheduler::new();
        assert_eq!(
            scheduler.request_manual(false),
            ManualReconcileOutcome::Disabled
        );

        scheduler.set_gate(ReconcileGate::Dragging, false);
        assert_eq!(
            scheduler.request_manual(true),
            ManualReconcileOutcome::Queued
        );
        assert!(
            scheduler.take_for_tick().is_none(),
            "a queued manual request cannot bypass a closed gate"
        );

        scheduler.set_gate(ReconcileGate::Dragging, true);
        assert!(
            scheduler
                .take_for_tick()
                .expect("queued manual request leaves a dirty mark")
                .contains(DirtyReason::ManualReconcile)
        );

        assert_eq!(scheduler.request_manual(true), ManualReconcileOutcome::Ran);
        assert!(
            scheduler.take_for_tick().is_none(),
            "a manual run clears only the mark it starts with"
        );
    }

    #[test]
    fn a_fact_arriving_during_a_flush_is_left_for_the_next_tick() {
        let mut scheduler = ReconcileScheduler::new();
        scheduler.mark_dirty(DirtyReason::WindowAppeared);
        let _running_mark = scheduler.take_for_tick().expect("first tick starts");
        scheduler.mark_dirty(DirtyReason::WindowMoved);

        assert!(
            scheduler
                .take_for_tick()
                .expect("the second tick sees the mid-flush fact")
                .contains(DirtyReason::WindowMoved)
        );
    }

    #[test]
    fn sync_tick_always_lays_out_and_only_checks_focus_without_membership_change() {
        assert_eq!(SyncStep::steps(true), vec![SyncStep::Layout]);
        assert_eq!(
            SyncStep::steps(false),
            vec![SyncStep::Layout, SyncStep::FocusCheck]
        );
    }

    #[test]
    fn requeue_for_tick_preserves_reasons_without_recounting() {
        let mut scheduler = ReconcileScheduler::new();
        scheduler.mark_dirty(DirtyReason::WindowMoved);
        let mark = scheduler.take_for_tick().expect("dirty mark taken");
        scheduler.requeue_for_tick(mark);

        assert_eq!(
            scheduler
                .dirty_reason_counts()
                .get(&DirtyReason::WindowMoved)
                .copied(),
            Some(1)
        );
        assert!(
            scheduler
                .take_for_tick()
                .expect("requeued mark survives to next tick")
                .contains(DirtyReason::WindowMoved)
        );
    }
}
