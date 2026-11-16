//! Dirty marks, reconciliation gates, scheduler state, and sync-tick ordering.

use std::collections::BTreeSet;
use std::time::Duration;

pub const DEFAULT_RECONCILE_INTERVAL: Duration = Duration::from_millis(300);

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
    ManualReconcile,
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
}

impl ManualReconcileOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Queued => "queued",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileScheduler {
    interval: Duration,
    dirty: DirtyMark,
    closed_gates: BTreeSet<ReconcileGate>,
}

impl Default for ReconcileScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl ReconcileScheduler {
    pub fn new() -> Self {
        Self {
            interval: DEFAULT_RECONCILE_INTERVAL,
            dirty: DirtyMark::default(),
            closed_gates: BTreeSet::new(),
        }
    }

    pub const fn interval(&self) -> Duration {
        self.interval
    }

    pub fn mark_dirty(&mut self, reason: DirtyReason) {
        self.dirty.insert(reason);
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

    /// Clears the mark before the caller executes the flush. Facts arriving
    /// while the caller runs insert into the now-empty mark and survive into
    /// the next tick.
    pub fn take_for_tick(&mut self) -> Option<DirtyMark> {
        if self.dirty.is_empty() || !self.gates_open() {
            return None;
        }
        Some(std::mem::take(&mut self.dirty))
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
    use super::{
        DEFAULT_RECONCILE_INTERVAL, DirtyReason, ManualReconcileOutcome, ReconcileGate,
        ReconcileScheduler, SyncStep,
    };
    use std::time::Duration;

    #[test]
    fn events_only_mark_dirty_and_the_default_tick_is_three_tenths() {
        let mut scheduler = ReconcileScheduler::new();
        assert_eq!(scheduler.interval(), Duration::from_millis(300));
        assert_eq!(scheduler.interval(), DEFAULT_RECONCILE_INTERVAL);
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
}
