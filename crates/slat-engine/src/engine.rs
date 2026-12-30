//! Two-phase same-frame convergence engine.
//!
//! `observe(now)` performs the read phase: platform snapshot readiness,
//! batched visible-frame sampling for handles awaiting settlement, and input
//! drain. The daemon then translates the snapshot into `WorldFacts`, runs the
//! pure core, and derives a [`DesiredState`]. `converge(now, &desired)` is the
//! write/confirmation phase: it advances the settlement confirmer, the desired
//! ledger, the frame timeline and `platform.advance(now)`.
//!
//! The engine knows only [`PlatformWindow`] handles; core logical identities never
//! enter this crate. No clock is read here — every entry point takes `now`.

mod visible;

use crate::timeline::{FrameTimeline, FrameTimelineSpec, TimelineFrame};
use crate::write_settlement::{
    ORIGIN_TOLERANCE, PendingWrite, SIZE_TOLERANCE, WriteOutcome, WriteSettlement,
    WriteSettlementConfirmer,
};
use crate::{
    DesiredState, DesiredStateLedger, DesiredVisibility, DesiredWindow, DesiredWindowKind,
    DesiredWrite, DesiredWriteLeg, LedgerWindowKind,
};
use slat_core::{ProcessId, Rect};
use slat_platform_api::{
    FrameSample, InputEvent, Phase, PlaceRequest, Platform, PlatformWindow, SnapshotReadiness,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// Wake reason delivered to [`Engine::wake`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeReason {
    Input,
    External,
    ManualReconcile,
}

/// Engine construction parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    pub own_pid: ProcessId,
    pub timeline: FrameTimelineSpec,
    pub write_desired: bool,
    pub max_settle_rounds: u32,
}

impl EngineConfig {
    pub fn new(own_pid: ProcessId) -> Self {
        Self {
            own_pid,
            timeline: FrameTimelineSpec::INSTANT,
            write_desired: true,
            max_settle_rounds: crate::DEFAULT_MAX_SETTLE_ROUNDS,
        }
    }
}

/// Phase-one observation report.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservationReport {
    pub snapshot: SnapshotReadiness,
    pub frames: Vec<FrameSample>,
    pub input: Vec<InputEvent>,
}

/// Phase-two convergence report.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvergenceReport {
    pub settled: Vec<(PlatformWindow, WriteOutcome)>,
    pub converged: bool,
}

/// Two-phase convergence engine owning the desired ledger, settlement
/// confirmer, and frame timeline for one platform primitive seam.
pub struct Engine<P: Platform> {
    platform: P,
    config: EngineConfig,
    ledger: DesiredStateLedger,
    confirmer: WriteSettlementConfirmer,
    timeline: FrameTimeline,
    last_observed: BTreeMap<PlatformWindow, Rect>,
    placed_targets: BTreeMap<PlatformWindow, Rect>,
    /// The write contract of the last placement issued for a window.
    placed_writes: BTreeMap<PlatformWindow, DesiredWrite>,
    /// Last desired target handed in for a window, so a Floating external
    /// move can be told apart from a fresh desired change.
    last_desired_targets: BTreeMap<PlatformWindow, Rect>,
    last_desired_writes: BTreeMap<PlatformWindow, DesiredWrite>,
    /// Windows whose current desired visibility is Hidden: `hide` is issued
    /// once on the shown→hidden edge, and `show` once on the reverse edge.
    hidden_windows: BTreeSet<PlatformWindow>,
    /// Handles whose latest observe sample was `visible_frame: None`:
    /// invisible is not Gone and does not settle a write, but it also leaves
    /// the convergence set instead of holding the tick loop awake.
    invisible_windows: BTreeSet<PlatformWindow>,
    /// Set by a manual reconcile wake: the next converge may re-place through
    /// an otherwise suppressed stable deviation.
    force_recheck: bool,
    timeline_before: BTreeMap<PlatformWindow, Rect>,
    timeline_kinds: BTreeMap<PlatformWindow, LedgerWindowKind>,
    timeline_writes: BTreeMap<PlatformWindow, DesiredWrite>,
    unreported_settled: Vec<WriteSettlement>,
    last_now: Option<Instant>,
    woken: bool,
}

impl<P: Platform> Engine<P> {
    pub fn new(platform: P, own_pid: ProcessId) -> Self {
        Self::with_config(platform, EngineConfig::new(own_pid))
    }

    pub fn with_config(platform: P, config: EngineConfig) -> Self {
        Self {
            platform,
            config,
            ledger: DesiredStateLedger::new(config.own_pid),
            confirmer: WriteSettlementConfirmer::with_max_rounds(config.max_settle_rounds),
            timeline: FrameTimeline::new(config.timeline),
            last_observed: BTreeMap::new(),
            placed_targets: BTreeMap::new(),
            placed_writes: BTreeMap::new(),
            last_desired_targets: BTreeMap::new(),
            last_desired_writes: BTreeMap::new(),
            hidden_windows: BTreeSet::new(),
            invisible_windows: BTreeSet::new(),
            force_recheck: false,
            timeline_before: BTreeMap::new(),
            timeline_kinds: BTreeMap::new(),
            timeline_writes: BTreeMap::new(),
            unreported_settled: Vec::new(),
            last_now: None,
            woken: false,
        }
    }

    pub fn platform(&self) -> &P {
        &self.platform
    }

    pub fn platform_mut(&mut self) -> &mut P {
        &mut self.platform
    }

    pub fn ledger(&self) -> &DesiredStateLedger {
        &self.ledger
    }

    pub fn ledger_mut(&mut self) -> &mut DesiredStateLedger {
        &mut self.ledger
    }

    pub fn confirmer(&self) -> &WriteSettlementConfirmer {
        &self.confirmer
    }

    pub fn confirmer_mut(&mut self) -> &mut WriteSettlementConfirmer {
        &mut self.confirmer
    }

    pub fn timeline(&self) -> &FrameTimeline {
        &self.timeline
    }

    pub fn submit_writes(&mut self, writes: impl IntoIterator<Item = PendingWrite>) {
        self.confirmer.submit(writes);
    }

    /// Settlements already resolved during the last `observe`, for the daemon
    /// to update its telemetry before `converge` consumes the report.
    pub fn take_settled(&mut self) -> Vec<WriteSettlement> {
        std::mem::take(&mut self.unreported_settled)
    }

    /// Phase one (same frame as the core orchestration): sample snapshot
    /// readiness, visible frames for handles awaiting confirmation, and input.
    /// No window write is issued here.
    pub fn observe(&mut self, now: Instant) -> ObservationReport {
        self.last_now = Some(now);
        self.woken = false;
        let snapshot = self.platform.snapshot();
        let mut handles = BTreeSet::new();
        handles.extend(self.confirmer.pending_window_ids());
        handles.extend(self.timeline.active_windows());
        handles.extend(self.ledger.windows());
        let handles: Vec<PlatformWindow> = handles.into_iter().collect();
        let frames = if handles.is_empty() {
            Vec::new()
        } else {
            match self.platform.observe_frames(&handles) {
                Ok(frames) => {
                    self.record_observed_frames(&frames);
                    frames
                }
                Err(_) => Vec::new(),
            }
        };
        let input = self.platform.drain_input();
        ObservationReport {
            snapshot,
            frames,
            input,
        }
    }

    /// Phase two: advance writes, interpolation, confirmation, and the ledger
    /// from `desired`, then drive `platform.advance(now)`.
    pub fn converge(&mut self, now: Instant, desired: &DesiredState) -> ConvergenceReport {
        self.last_now = Some(now);
        let settled = self
            .take_settled()
            .into_iter()
            .map(|item| (item.window, item.outcome))
            .collect();
        if self.config.write_desired {
            let desired_ids: BTreeSet<PlatformWindow> =
                desired.windows.iter().map(|window| window.id).collect();
            self.retain_desired_membership(&desired_ids);
            for window in &desired.windows {
                self.apply_desired_window(window, now);
            }
            self.advance_timeline(now);
        } else {
            self.advance_timeline(now);
        }
        self.force_recheck = false;
        self.platform.advance(now);
        let converged = self.is_converged(desired);
        ConvergenceReport { settled, converged }
    }

    fn advance_timeline(&mut self, now: Instant) {
        let steps = self.timeline.advance(now);
        for step in steps {
            match step {
                TimelineFrame::Moving { window, frame, .. } => {
                    let write = self
                        .timeline_writes
                        .get(&window)
                        .copied()
                        .unwrap_or_default();
                    self.platform
                        .place(window, place_request(frame, Phase::Moving, false, write));
                }
                TimelineFrame::Arrived { window, frame, .. } => {
                    let before = self.timeline_before.remove(&window);
                    let write = self.timeline_writes.remove(&window).unwrap_or_default();
                    let kind = self
                        .timeline_kinds
                        .remove(&window)
                        .unwrap_or_else(|| desired_ledger_kind(self.ledger.entry(window), None));
                    self.place(window, frame, Phase::Arrived, false, before, kind, write);
                }
            }
        }
    }

    fn sample_current_frame(&mut self, window: PlatformWindow) -> Option<Rect> {
        self.platform
            .observe_frames(&[window])
            .ok()?
            .into_iter()
            .find(|sample| sample.window == window)
            .and_then(|sample| sample.visible_frame)
    }

    fn confirmer_note(&mut self, window: PlatformWindow, kind: LedgerWindowKind) {
        self.ledger.note_pending_kind(window, None, kind);
    }

    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        window: PlatformWindow,
        frame: Rect,
        phase: Phase,
        constrain: bool,
        before: Option<Rect>,
        kind: LedgerWindowKind,
        write: DesiredWrite,
    ) {
        self.platform
            .place(window, place_request(frame, phase, constrain, write));
        self.placed_writes.insert(window, write);
        self.invisible_windows.remove(&window);
        self.ledger.note_pending_kind(window, None, kind);
        self.confirmer.submit([PendingWrite {
            window,
            before,
            target: frame,
            constrained: constrain,
        }]);
    }

    /// Issue the ordered prelude legs captured before `frame` lands (for
    /// example the park arm of an unpark write) through the same platform
    /// seam, keeping the ledger and settlement confirmer on the final write.
    #[allow(clippy::too_many_arguments)]
    fn issue_write_legs(
        &mut self,
        window: PlatformWindow,
        frame: Rect,
        phase: Phase,
        constrain: bool,
        before: Option<Rect>,
        kind: LedgerWindowKind,
        write: DesiredWrite,
        legs: &[DesiredWriteLeg],
    ) {
        let prelude = if legs.last().is_some_and(|leg| {
            leg.frame == frame && leg.write == write && leg.constrain == constrain
        }) {
            &legs[..legs.len() - 1]
        } else {
            legs
        };
        for leg in prelude {
            self.platform.place(
                window,
                place_request(leg.frame, phase, leg.constrain, leg.write),
            );
        }
        self.place(window, frame, phase, constrain, before, kind, write);
    }

    fn is_converged(&self, desired: &DesiredState) -> bool {
        if !self.timeline.is_empty() {
            return false;
        }
        if self
            .confirmer
            .pending_window_ids()
            .into_iter()
            .any(|window| !self.invisible_windows.contains(&window))
        {
            return false;
        }
        desired.windows.iter().all(|window| {
            if window.visibility == DesiredVisibility::Hidden
                || self.hidden_windows.contains(&window.id)
            {
                return true;
            }
            if self.confirmer.is_pending(window.id) && self.invisible_windows.contains(&window.id) {
                // An invisible window cannot settle a frame write; it leaves
                // the convergence set instead of holding the loop awake.
                return true;
            }
            let Some(entry) = self.ledger.entry(window.id) else {
                return false;
            };
            let observed = self.last_observed.get(&window.id);
            let target_match = frames_close(entry.frame, window.frame)
                && observed.is_none_or(|sample| frames_close(*sample, window.frame));
            let stable_suppressed = entry.last_outcome == "stable"
                && self.placed_targets.get(&window.id) == Some(&window.frame)
                && !frames_close(entry.frame, window.frame)
                && observed.is_none_or(|sample| frames_close(*sample, entry.frame));
            let floating_accepted = window.kind == DesiredWindowKind::Floating
                && observed.is_some_and(|sample| frames_close(entry.frame, *sample));
            target_match || stable_suppressed || floating_accepted
        })
    }

    pub fn wake(&mut self, reason: WakeReason) {
        self.woken = true;
        if matches!(reason, WakeReason::ManualReconcile) {
            self.force_recheck = true;
            self.ledger.clear_all_drift_suppressions();
        }
    }

    pub fn is_woken(&self) -> bool {
        self.woken
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        match (self.timeline.next_deadline(), self.platform.next_deadline()) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        }
    }
}

fn place_request(frame: Rect, phase: Phase, constrain: bool, write: DesiredWrite) -> PlaceRequest {
    PlaceRequest {
        frame,
        axes: write.axes,
        reach: write.reach,
        constrain,
        interactive: write.interactive,
        phase,
        pid: write.pid,
        kind: write.kind,
    }
}

fn ledger_kind_for(window: &DesiredWindow) -> LedgerWindowKind {
    match window.kind {
        DesiredWindowKind::Floating => LedgerWindowKind::Floating,
        DesiredWindowKind::Tiled => LedgerWindowKind::Tiled,
    }
}

fn desired_ledger_kind(
    entry: Option<&crate::DesiredEntry>,
    desired: Option<&DesiredWindow>,
) -> LedgerWindowKind {
    desired
        .map(ledger_kind_for)
        .or_else(|| entry.map(|entry| entry.kind))
        .unwrap_or(LedgerWindowKind::Tiled)
}

/// Whether two frames agree within the settled tolerance.
pub fn frames_close(lhs: Rect, rhs: Rect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() <= ORIGIN_TOLERANCE
        && (lhs.origin.y - rhs.origin.y).abs() <= ORIGIN_TOLERANCE
        && (lhs.size.width - rhs.size.width).abs() <= SIZE_TOLERANCE
        && (lhs.size.height - rhs.size.height).abs() <= SIZE_TOLERANCE
}
