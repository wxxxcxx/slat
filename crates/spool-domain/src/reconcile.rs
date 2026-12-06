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
    /// The system's focused window changed. The reconcile adopts it like an
    /// application activation, so the focus truth still comes from one path.
    FocusChanged,
    SessionWindowSetChanged,
    StageManagerChanged,
    ManualReconcile,
    /// A stand-in rebuild is still waiting for the per-tick rebuild budget.
    /// This is not a new timer: it only asks the next reconcile to consume the
    /// entries that the current pass could not present.
    StandinRebuildPending,
    /// A presented stand-in has no capability read yet, so its control cluster
    /// is withheld instead of drawn as a row of disabled buttons. This is not
    /// a new timer: it asks the next reconcile boundary to take the bounded
    /// Accessibility read that the pointer path must never take.
    StandinCapabilityPending,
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
    /// A tween exemption expired (ADR-0044 Amendment 6): the next reconcile
    /// judges the settled frame against the WindowServer and rewrites only
    /// the axes that missed. The pass must be an `Instant` one, so this
    /// reason deliberately stays in [`DirtyMark::pass_origin`]'s
    /// `Background` arm: a background pass never begins a layout animation,
    /// so the corrective write cannot re-arm the exemption it just consumed.
    TweenSettleCheck,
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
            Self::FocusChanged => "focusChanged",
            Self::SessionWindowSetChanged => "sessionWindowSetChanged",
            Self::StageManagerChanged => "stageManagerChanged",
            Self::ManualReconcile => "manualReconcile",
            Self::StandinRebuildPending => "standinRebuildPending",
            Self::StandinCapabilityPending => "standinCapabilityPending",
            Self::LayoutFactsUnreadable => "layoutFactsUnreadable",
            Self::ReconcileFactsUnreadable => "reconcileFactsUnreadable",
            Self::FocusUnreadable => "focusUnreadable",
            Self::ControlActionGrace => "controlActionGrace",
            Self::TweenSettleCheck => "tweenSettleCheck",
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

    /// The layout pass origin this mark reconciles under (ADR-0042). The
    /// animatable reasons win in a fixed priority order over `Background`:
    /// a display topology change reflows first, then the user's explicit
    /// Manual Reconcile, then a tile removal (closed/minimized/hidden,
    /// item #131). Everything else — WindowMoved/WindowResized event churn
    /// above all — stays instant so an event storm never animates.
    pub fn pass_origin(&self) -> crate::PassOrigin {
        if self.reasons.contains(&DirtyReason::DisplaysChanged) {
            crate::PassOrigin::DisplayReflow
        } else if self.reasons.contains(&DirtyReason::ManualReconcile) {
            crate::PassOrigin::Reconcile
        } else if self.reasons.iter().any(|reason| {
            matches!(
                reason,
                DirtyReason::WindowVanished
                    | DirtyReason::WindowMinimized
                    | DirtyReason::ApplicationHidden
                    | DirtyReason::ApplicationTerminated
            )
        }) {
            crate::PassOrigin::WindowGone
        } else {
            crate::PassOrigin::Background
        }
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
    /// The pass ran but could not read the facts it needed, so it did not
    /// finish and must not be counted as a completed reconcile. A membership
    /// failure leaves a retry mark for the next engine loop; a display
    /// inventory failure is left to the display/Space event sources.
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

#[cfg(test)]
mod tests {
    use super::{DirtyReason, ManualReconcileOutcome, ReconcileGate, ReconcileScheduler};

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

    /// Item #131's origin mapping: each removal entry animates the survivors,
    /// the display/manual entries keep their ticket-05 origins, and a plain
    /// move/resize churn stays Background-instant even when it shares a mark
    /// with an animatable reason (priority is fixed, not "any reason wins
    /// over Background" — but noise alone never lifts the origin).
    #[test]
    fn dirty_marks_pick_their_pass_origin_by_reason() {
        use crate::PassOrigin;

        let mark_of = |reasons: &[DirtyReason]| {
            let mut scheduler = ReconcileScheduler::new();
            for reason in reasons {
                scheduler.mark_dirty(*reason);
            }
            scheduler
                .take_for_tick()
                .map(|mark| mark.pass_origin())
                .unwrap_or(PassOrigin::Background)
        };
        // The removal entries (item #131).
        assert_eq!(
            mark_of(&[DirtyReason::WindowVanished]),
            PassOrigin::WindowGone
        );
        assert_eq!(
            mark_of(&[DirtyReason::WindowMinimized]),
            PassOrigin::WindowGone
        );
        assert_eq!(
            mark_of(&[DirtyReason::ApplicationHidden]),
            PassOrigin::WindowGone
        );
        assert_eq!(
            mark_of(&[DirtyReason::ApplicationTerminated]),
            PassOrigin::WindowGone
        );
        // The ticket-05 entries keep their origins.
        assert_eq!(
            mark_of(&[DirtyReason::DisplaysChanged]),
            PassOrigin::DisplayReflow
        );
        assert_eq!(
            mark_of(&[DirtyReason::ManualReconcile]),
            PassOrigin::Reconcile
        );
        // Event-storm noise and unrelated facts stay instant.
        assert_eq!(mark_of(&[DirtyReason::WindowMoved]), PassOrigin::Background);
        assert_eq!(
            mark_of(&[DirtyReason::WindowResized]),
            PassOrigin::Background
        );
        assert_eq!(
            mark_of(&[DirtyReason::ApplicationActivated]),
            PassOrigin::Background
        );
        assert_eq!(mark_of(&[]), PassOrigin::Background);
        // A removal plus move noise in one mark still animates once — the
        // coalesced pass carries the animatable reason.
        assert_eq!(
            mark_of(&[DirtyReason::WindowMoved, DirtyReason::WindowVanished]),
            PassOrigin::WindowGone
        );
    }
}
