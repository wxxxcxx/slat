//! Dirty marks, reconciliation gates, scheduler state, and loop-boundary ordering.
//!
//! Pure scheduling values extracted from `slat-domain` into `slat-engine`; no
//! clock is read here, the caller injects the tick boundary.

use std::collections::{BTreeMap, BTreeSet};

/// Which code path started a layout pass — fact data a strategy may key on,
/// never an animation permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOrigin {
    /// A command entry: insert, ratio, Slot Profile.
    Command,
    /// A keyboard swap or container swap: the ADR-0044 tracer entry.
    Swap,
    /// A reconcile pass the user asked for explicitly (Manual Reconcile).
    Reconcile,
    /// A display topology change reflowing the surviving displays' Spaces.
    DisplayReflow,
    /// A tile left the layout — closed, minimized or hidden — and the pass
    /// reflows the survivors into the freed space.
    WindowGone,
    /// Every other caller.
    Background,
}

impl PassOrigin {
    pub const fn begins_layout_animation(self) -> bool {
        matches!(
            self,
            Self::Command | Self::Swap | Self::Reconcile | Self::DisplayReflow | Self::WindowGone
        )
    }
}
/// Why the engine was marked dirty for the next reconcile boundary.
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
    pub fn pass_origin(&self) -> PassOrigin {
        if self.reasons.contains(&DirtyReason::DisplaysChanged) {
            PassOrigin::DisplayReflow
        } else if self.reasons.contains(&DirtyReason::ManualReconcile) {
            PassOrigin::Reconcile
        } else if self.reasons.iter().any(|reason| {
            matches!(
                reason,
                DirtyReason::WindowVanished
                    | DirtyReason::WindowMinimized
                    | DirtyReason::ApplicationHidden
                    | DirtyReason::ApplicationTerminated
            )
        }) {
            PassOrigin::WindowGone
        } else {
            PassOrigin::Background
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

    /// Whether the scheduler still holds work for the next tick: an unflushed
    /// dirty mark or a closed reconcile gate. The single tick scheduler keeps
    /// the loop-Hz cadence while this is true.
    pub fn has_pending_work(&self) -> bool {
        !self.dirty.is_empty() || !self.closed_gates.is_empty()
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
