//! The staged size leg of an animated both-axes write (Item #145 ticket 2).
//!
//! ADR-0044 §1 writes a direct-path frame in one placement. That placement
//! cannot be interpolated by the application when the origin and the size both
//! change: the size component lands at once while the position still
//! animates. So an animated write is split by axes. A change on one axis only
//! is written as that axis alone. A change on both is written serially: the
//! position leg in the layout pass, then this module's size leg.
//!
//! The engine loop advances the pending legs from its 60 Hz `on_tick`: a leg
//! is ready once the WindowServer reports the window's origin within
//! [`ORIGIN_TOLERANCE`] of the target for [`ANIMATED_SIZE_STAGE_ARRIVAL_TICKS`]
//! consecutive ticks, or once [`ANIMATED_SIZE_STAGE_DEADLINE`] has passed
//! since its pass — whichever comes first. The ready leg is written with
//! [`WriteAxes::SizeOnly`], still with animation intent, and re-arms the echo
//! ledger and the Layout Memory tween exemption around it.
//!
//! Every leg is keyed by window, so a new write for a window replaces its
//! pending leg; every interruption class drops the table through
//! [`EngineHost::cancel_staged_animated`] or the per-window removes at the
//! write entries.

use super::{EngineDesktop, EngineHost};
use spool_domain::{
    DiagnosticsReporting, FrameTransition, LAYOUT_TRANSITION_ECHO_EXEMPTION, LayoutPassReport,
    LayoutWindowStatus, ORIGIN_TOLERANCE, Reach, Rect, SpaceId, TransitionKind, WindowId,
    WindowWriting, WriteAxes, WriteIntent, WriteKind,
};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How long a size leg waits for its position leg to arrive before it is
/// written regardless: the measured application tween bound (0.27 s at the
/// slowest of the four spike apps) plus scheduling margin. Bounded, so a leg
/// whose origin never reads as arrived still lands (engineering rule 5).
pub(in crate::engine_host) const ANIMATED_SIZE_STAGE_DEADLINE: Duration =
    Duration::from_millis(320);

/// Consecutive 60 Hz ticks the WindowServer must report the origin arrived
/// before the size leg is written: two reads filter a single torn frame.
pub(in crate::engine_host) const ANIMATED_SIZE_STAGE_ARRIVAL_TICKS: u8 = 2;

/// One window's pending size leg.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::engine_host) struct PendingAnimatedSizeStage {
    pub(super) space_id: Option<SpaceId>,
    pub(super) target_frame: Rect,
    pub(super) from_frame: Rect,
    pub(super) interactive: bool,
    pub(super) deadline: Instant,
    pub(super) origin_arrived_ticks: u8,
}

/// The origin of `observed` is within [`ORIGIN_TOLERANCE`] of `target`'s on
/// both axes.
pub(super) fn origin_arrived(observed: Rect, target: Rect) -> bool {
    (observed.origin.x - target.origin.x).abs() <= ORIGIN_TOLERANCE
        && (observed.origin.y - target.origin.y).abs() <= ORIGIN_TOLERANCE
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Record the size legs the layout pass `report` owes.
    ///
    /// Called right after `arm_tween_exemptions` at each animated write
    /// entry. A written both-axes animated transition queues its leg; a
    /// window the pass rejected, or wrote without a size stage, drops any leg
    /// it still owed — the newest write wins. A window under a control
    /// action's grace period, or in `excluded` (the drag-follow set, written
    /// through instantly), never queues.
    ///
    /// A skipped window cancels its pending leg only when the skip's target
    /// differs from the leg's: a same-target `AlreadyAtTarget` is the pass
    /// observing the position leg it already wrote, not a new decision.
    pub(super) fn register_staged_animated_writes(
        &mut self,
        report: &LayoutPassReport,
        space_id: Option<SpaceId>,
        interactive: bool,
        excluded: &BTreeSet<WindowId>,
        pass_now: Instant,
    ) {
        let grace = self.control_grace();
        for result in &report.window_results {
            let window_id = result.window_id;
            match &result.status {
                LayoutWindowStatus::Written(_) => {
                    self.pending_animated_size_stages.remove(&window_id);
                    let transition = result.transition;
                    let Some(from_frame) = transition.from else {
                        continue;
                    };
                    if transition.kind != TransitionKind::Animated
                        || excluded.contains(&window_id)
                        || grace.contains(window_id)
                        || !spool_domain::classify_animated_write_axes(
                            transition.from,
                            transition.to,
                        )
                        .needs_size_stage
                    {
                        continue;
                    }
                    self.pending_animated_size_stages.insert(
                        window_id,
                        PendingAnimatedSizeStage {
                            space_id,
                            target_frame: transition.to,
                            from_frame,
                            interactive,
                            deadline: pass_now + ANIMATED_SIZE_STAGE_DEADLINE,
                            origin_arrived_ticks: 0,
                        },
                    );
                }
                LayoutWindowStatus::Rejected { .. } => {
                    self.pending_animated_size_stages.remove(&window_id);
                }
                LayoutWindowStatus::Skipped(_) => {
                    if self
                        .pending_animated_size_stages
                        .get(&window_id)
                        .is_some_and(|stage| stage.target_frame != result.transition.to)
                    {
                        self.pending_animated_size_stages.remove(&window_id);
                    }
                }
            }
        }
    }

    /// Advance every pending size leg to the clock `now` and write the ones
    /// that are ready. See the module docs for the readiness rule.
    pub(super) fn advance_pending_animated_size_stages(&mut self, now: Instant) {
        if self.pending_animated_size_stages.is_empty() {
            return;
        }
        // The legs are layout writes; every gate that stops layout writes
        // stops them too, and an interactive gesture owns the frames.
        if !self.facts.effective_tiling_enabled()
            || !self.desktop_io_enabled
            || self.split_handle_drag.is_active()
            || self.slot_drag.is_some()
        {
            self.cancel_staged_animated("layout writes are gated");
            return;
        }
        let pending = std::mem::take(&mut self.pending_animated_size_stages);
        for (window_id, mut stage) in pending {
            // The grace may have been entered after the pass queued the leg:
            // the action owns the window's next frame, so the leg is dropped
            // and the next layout pass re-judges the window.
            if self.control_grace().contains(window_id) {
                self.report_staged_animated_cancelled(
                    window_id,
                    "control action grace entered before the size leg",
                );
                continue;
            }
            let ready = if now >= stage.deadline {
                true
            } else if let Some(observed) = self.desktop.window_server_frame(window_id) {
                if origin_arrived(observed, stage.target_frame) {
                    stage.origin_arrived_ticks = stage.origin_arrived_ticks.saturating_add(1);
                    stage.origin_arrived_ticks >= ANIMATED_SIZE_STAGE_ARRIVAL_TICKS
                } else {
                    stage.origin_arrived_ticks = 0;
                    false
                }
            } else {
                // Unreadable this tick: no evidence either way, keep the count.
                false
            };
            if !ready {
                self.pending_animated_size_stages.insert(window_id, stage);
                continue;
            }
            self.write_animated_size_stage(window_id, stage, now);
        }
    }

    /// Send one ready size leg and re-arm the echo ledger and the Layout
    /// Memory tween exemption around it.
    fn write_animated_size_stage(
        &mut self,
        window_id: WindowId,
        stage: PendingAnimatedSizeStage,
        now: Instant,
    ) {
        let result = self.writer.write(
            window_id,
            WriteIntent {
                frame: stage.target_frame,
                kind: WriteKind::Place {
                    transition: TransitionKind::Animated,
                    reach: Reach::Visible,
                    clamping: false,
                    pid: None,
                    interactive: stage.interactive,
                    axes: WriteAxes::SizeOnly,
                },
            },
        );
        if let Err(error) = result {
            self.report_window_error(
                "animated size stage write refused",
                window_id,
                error.to_string(),
            );
            return;
        }
        // The size leg starts from the frame the position leg reached: the
        // target origin at the old size.
        let stage2_from = Rect::new(
            stage.target_frame.origin.x,
            stage.target_frame.origin.y,
            stage.from_frame.size.width,
            stage.from_frame.size.height,
        );
        let transition = FrameTransition {
            from: Some(stage2_from),
            to: stage.target_frame,
            kind: TransitionKind::Animated,
        };
        self.echo_ledger
            .arm_pass_writes(now, &[(window_id, transition)]);
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(stage.space_id) {
            memory.rearm_tween_exemption(window_id, now + LAYOUT_TRANSITION_ECHO_EXEMPTION);
        }
    }

    /// Drop every leg whose window is not on a Visible Space. An unreadable
    /// display inventory cannot vouch for any Space, so every leg is dropped.
    pub(super) fn cancel_staged_animated_outside_visible_spaces(&mut self) {
        match self.visible_spaces() {
            Ok(visible) => {
                let visible = visible.into_iter().map(|(space, _)| space).collect();
                self.retain_staged_animated_in_visible_spaces(&visible);
            }
            Err(_) => self.cancel_staged_animated("visible spaces unreadable"),
        }
    }

    /// Keep only the legs whose Space is in `visible_space_ids`. A leg with
    /// no Space (the pass had no current Space) is dropped with the rest.
    pub(super) fn retain_staged_animated_in_visible_spaces(
        &mut self,
        visible_space_ids: &BTreeSet<SpaceId>,
    ) {
        self.pending_animated_size_stages.retain(|_, stage| {
            stage
                .space_id
                .is_some_and(|space| visible_space_ids.contains(&space))
        });
    }

    /// Drop the legs of windows that left management (`keep` is the set the
    /// reconcile still manages).
    pub(super) fn retain_staged_animated_for_kept_windows(&mut self, keep: &BTreeSet<WindowId>) {
        self.pending_animated_size_stages
            .retain(|window_id, _| keep.contains(window_id));
    }

    /// Drop every pending leg. The one cancel entry for an interruption class
    /// that owes no window (tiling off, a live gesture, an application event,
    /// a Manual Reconcile): `reason` names it in diagnostics.
    pub(super) fn cancel_staged_animated(&mut self, reason: &str) {
        if self.pending_animated_size_stages.is_empty() {
            return;
        }
        for window_id in self.pending_animated_size_stages.keys() {
            self.report_staged_animated_cancelled(*window_id, reason);
        }
        self.pending_animated_size_stages.clear();
    }

    /// Name one dropped leg in diagnostics: the window stays at "new origin,
    /// old size" until the next layout pass re-judges it, which must be
    /// visible rather than silent (engineering rule 5).
    fn report_staged_animated_cancelled(&self, window_id: WindowId, reason: &str) {
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason.to_string());
        self.desktop_diagnostics
            .report(spool_domain::DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "animated size stage cancelled",
                fields,
                std::collections::BTreeMap::new(),
            ));
    }

    /// Test seam: the pending legs, by window.
    #[cfg(test)]
    pub(in crate::engine_host) fn pending_animated_size_stage(
        &self,
        window_id: WindowId,
    ) -> Option<PendingAnimatedSizeStage> {
        self.pending_animated_size_stages.get(&window_id).copied()
    }
}
