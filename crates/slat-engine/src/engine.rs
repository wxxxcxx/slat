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

use crate::timeline::{FrameTimeline, FrameTimelineSpec, TimelineFrame};
use crate::write_settlement::{
    ORIGIN_TOLERANCE, PendingWrite, SIZE_TOLERANCE, WriteOutcome, WriteSettlement,
    WriteSettlementConfirmer,
};
use crate::{
    DesiredState, DesiredStateLedger, DesiredVisibility, DesiredWindow, DesiredWindowKind,
    LedgerWindowKind,
};
use slat_core::{ProcessId, Rect};
use slat_platform_api::{
    FrameSample, InputEvent, Phase, PlaceRequest, Platform, PlatformWindow, Reach,
    SnapshotReadiness, WriteAxes,
};
use std::collections::BTreeMap;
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
    timeline_before: BTreeMap<PlatformWindow, Rect>,
    timeline_kinds: BTreeMap<PlatformWindow, LedgerWindowKind>,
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
            timeline_before: BTreeMap::new(),
            timeline_kinds: BTreeMap::new(),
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
        let mut handles = self.confirmer.pending_window_ids();
        for window in self.timeline.active_windows() {
            if !handles.contains(&window) {
                handles.push(window);
            }
        }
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

    fn record_observed_frames(&mut self, frames: &[FrameSample]) {
        let mut observed = BTreeMap::new();
        for sample in frames {
            if let Some(frame) = sample.visible_frame {
                observed.insert(sample.window, frame);
            }
        }
        for (window, frame) in &observed {
            self.last_observed.insert(*window, *frame);
        }
        let settled = self.confirmer.advance(&observed);
        for item in &settled {
            let fallback = desired_ledger_kind(self.ledger.entry(item.window), None);
            self.ledger
                .record_settled(item.window, item.outcome, fallback);
        }
        self.unreported_settled.extend(settled);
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
            for window in &desired.windows {
                self.apply_desired_window(window, now);
            }
            self.advance_timeline(now);
        } else {
            self.advance_timeline(now);
        }
        self.platform.advance(now);
        let converged = self.is_converged(desired);
        ConvergenceReport { settled, converged }
    }

    fn apply_desired_window(&mut self, window: &DesiredWindow, now: Instant) {
        let handle = window.id;
        let kind = ledger_kind_for(window);
        let target = window.frame;
        if self.timeline.is_active(handle) {
            if self.timeline.target(handle) != Some(target) {
                let from = self.timeline.frame_at(handle, now).unwrap_or(target);
                self.timeline.begin(handle, from, target, now);
                self.placed_targets.insert(handle, target);
            }
            return;
        }
        let observed = self
            .last_observed
            .get(&handle)
            .copied()
            .or_else(|| self.ledger.entry(handle).map(|entry| entry.frame))
            .or_else(|| self.sample_current_frame(handle));
        if let Some(entry) = self.ledger.entry(handle).copied() {
            if entry.last_outcome == "stable"
                && self.placed_targets.get(&handle) == Some(&target)
                && !frames_close(entry.frame, target)
            {
                // A stable deviation only ends this write round. Re-issuing
                // the same target every tick would fight the application's
                // clamp; wait for the sample, the target, or a manual
                // reconcile to change.
                return;
            }
            if frames_close(entry.frame, target) {
                return;
            }
        }
        if self.placed_targets.get(&handle) == Some(&target) && self.confirmer.is_pending(handle) {
            return;
        }
        let from = observed.unwrap_or(target);
        if self.config.timeline.duration.is_zero() {
            self.place(
                handle,
                target,
                Phase::Arrived,
                window.constrain,
                Some(from),
                kind,
            );
            self.placed_targets.insert(handle, target);
        } else {
            self.timeline_before.insert(handle, from);
            self.timeline_kinds.insert(handle, kind);
            self.timeline.begin(handle, from, target, now);
            self.placed_targets.insert(handle, target);
            self.confirmer_note(handle, kind);
        }
    }

    fn advance_timeline(&mut self, now: Instant) {
        let steps = self.timeline.advance(now);
        for step in steps {
            match step {
                TimelineFrame::Moving { window, frame, .. } => {
                    self.platform.place(
                        window,
                        PlaceRequest {
                            frame,
                            axes: WriteAxes::Full,
                            reach: Reach::Visible,
                            constrain: false,
                            interactive: false,
                            phase: Phase::Moving,
                            pid: None,
                        },
                    );
                }
                TimelineFrame::Arrived { window, frame, .. } => {
                    let before = self.timeline_before.remove(&window);
                    let kind = self
                        .timeline_kinds
                        .remove(&window)
                        .unwrap_or_else(|| desired_ledger_kind(self.ledger.entry(window), None));
                    self.place(window, frame, Phase::Arrived, false, before, kind);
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

    fn place(
        &mut self,
        window: PlatformWindow,
        frame: Rect,
        phase: Phase,
        constrain: bool,
        before: Option<Rect>,
        kind: LedgerWindowKind,
    ) {
        self.platform.place(
            window,
            PlaceRequest {
                frame,
                axes: WriteAxes::Full,
                reach: Reach::Visible,
                constrain,
                interactive: false,
                phase,
                pid: None,
            },
        );
        self.ledger.note_pending_kind(window, None, kind);
        self.confirmer.submit([PendingWrite {
            window,
            before,
            target: frame,
            constrained: constrain,
        }]);
    }

    fn is_converged(&self, desired: &DesiredState) -> bool {
        if !self.confirmer.is_empty() || !self.timeline.is_empty() {
            return false;
        }
        desired.windows.iter().all(|window| {
            if window.visibility == DesiredVisibility::Hidden {
                return true;
            }
            self.ledger.entry(window.id).is_some_and(|entry| {
                frames_close(entry.frame, window.frame)
                    || (entry.last_outcome == "stable"
                        && self.placed_targets.get(&window.id) == Some(&window.frame))
            })
        })
    }

    pub fn wake(&mut self, _reason: WakeReason) {
        self.woken = true;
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
