//! Pure three-state layout selection and the injected layout pass.

mod containment;
mod effect;
mod reconcile;
mod report;

pub use containment::{
    ORIGIN_TOLERANCE, PlannedWindowWrite, SIZE_TOLERANCE, WindowTileState,
    calculate_offscreen_rect, evaluate_window_state, evaluate_window_state_with_frame,
    planned_window_write, rectangles_within_tolerance,
};
pub use effect::LayoutEffect;
use effect::{WriteIntent, apply_effect, diff_fields, finish_effect, prepare_effect, write_effect};
#[cfg(test)]
use reconcile::CLAMPED_RETRY_LIMIT;
pub use reconcile::LayoutMemory;
use reconcile::{
    MismatchOutcome, MismatchProgress, MismatchReport, emit_window_error, handle_mismatch,
    in_place, report_clamped, report_error, report_frame_mismatch, report_standin_dismissal,
};
pub use report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};

use crate::{
    ContainerTree, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, InstantPresentation,
    LayoutConfig, LayoutPresentation, OffscreenCorner, PassFacts, PresentFrames,
    PresentationDecision, Rect, SnapshotTarget, StandInContent, StandInPresenter, WindowId,
    WindowLimits, WindowReading, WindowWriteError, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// The transition strategy selected for one window frame change.
///
/// `Instant` suppresses the target application's own frame animation (the
/// enhanced-UI guard) and is what every production layout write selects today.
/// `Animated` leaves the guard off so the application may interpolate the
/// move/resize; no production path constructs it since ticket 08 (ADR-0041
/// decision 5), and it stays as the write seam a future degraded policy could
/// select. A park, a restore, or any off-screen leg is always `Instant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Instant,
    Animated,
}

/// The bounded reconciliation exemption window around an animation-intent
/// write (ticket 02, ADR-0044 §4). The application tweens the frame over its
/// measured bound — 0.27s at the slowest of the four spike apps (Ghostty,
/// Chrome, Safari, Finder; `.scratch/native-anim-spike/conclusions.md`) —
/// while its accessibility readback already reports the target, so every
/// geometry echo and Fix A's compositor cross-check inside this window are
/// absorbed instead of judged, and both resume when it expires. The value is
/// the measured upper bound plus margin for scheduling jitter and slower
/// machines. It is a reconciliation correctness envelope, not a user
/// preference: a fixed constant, deliberately not configuration.
pub const LAYOUT_TRANSITION_ECHO_EXEMPTION: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameTransition {
    pub from: Option<Rect>,
    pub to: Rect,
    pub kind: TransitionKind,
}

/// Converts a window's current fact and target frame into the transition that
/// layout reports. Both production implementations report
/// `TransitionKind::Instant`; the trait stays as the seam a future degraded
/// policy could use to select `Animated`.
pub trait TransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InstantTransition;

impl TransitionPolicy for InstantTransition {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        FrameTransition {
            from,
            to,
            kind: TransitionKind::Instant,
        }
    }
}

/// The tiled path's named presentation policy.
///
/// Before ticket 08 an on-screen real→real change could leave the target
/// application's own frame animation on (`TransitionKind::Animated`) so the
/// application interpolated the move. That branch is retired (ADR-0041
/// decision 5, owner Q1): every layout change is carried by the stand-in
/// layer, so a tiled write is always instant even when both endpoints lie
/// fully inside the display and `windowFrameAnimation` is on. Park, restore
/// and proxy reveals keep their historical no-flash instant contract
/// (ADR-0021).
///
/// The type stays as the tiled path's named seam. `WindowWriting::place_animated`
/// remains for Floating Move (which writes through it directly), and
/// `TransitionKind::Animated` plus the `write_effect` branch remain as the
/// write seam a future degraded path could select.
#[derive(Debug, Clone, Copy, Default)]
pub struct OnScreenTransitionPolicy;

impl OnScreenTransitionPolicy {
    pub fn new() -> Self {
        Self
    }
}

impl TransitionPolicy for OnScreenTransitionPolicy {
    fn transition(&self, from: Option<Rect>, to: Rect) -> FrameTransition {
        InstantTransition.transition(from, to)
    }
}

/// Apply one remembered window state through the same prepare/write/finish
/// path as a layout pass. This is used by Maximize exit for a floating
/// target, which is not part of the Spine Tree projection.
pub fn apply_window_state(
    window_id: WindowId,
    state: WindowTileState,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) -> Result<(), WindowWriteError> {
    let effect = LayoutEffect::from_state(&state);
    prepare_effect(window_id, effect, standins);
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = write_effect(
        window_id,
        effect,
        WriteIntent {
            title: None,
            kind: TransitionKind::Instant,
        },
        writer,
        diagnostics,
        report,
    );
    if result.is_ok() {
        finish_effect(window_id, effect, standins);
        memory.record_applied(window_id, effect);
    }
    result
}

/// One window's restored presentation for a Maximize exit.
///
/// The caller derives it from engine truth alone: the Window Chain geometry and
/// the constraints Layout Memory already recorded during a readable pass. That
/// keeps the exit from waiting for a fresh Accessibility generation, which the
/// Maximize writes themselves just invalidated.
#[derive(Debug, Clone, PartialEq)]
pub struct MaximizeExitPlacement {
    pub window_id: WindowId,
    pub state: WindowTileState,
}

impl MaximizeExitPlacement {
    /// The frame this placement parks the real window at, or places it at.
    pub fn frame(&self) -> Rect {
        self.state.target_frame()
    }

    /// Whether the real window is meant to be visible after this placement.
    /// A `SnapshotProxy` parks it offscreen behind a stand-in instead.
    pub fn is_visible_placement(&self) -> bool {
        matches!(
            self.state,
            WindowTileState::Normal { .. } | WindowTileState::Centered { .. }
        )
    }
}

/// Apply a Maximize exit plan through the settled prepare/write/finish path
/// without reading live Accessibility facts.
///
/// Accepted writes are recorded in Layout Memory so the next reconcile sees the
/// restored presentation. A refused write leaves the previous park effect in
/// place, which is what makes the next dirty reconcile retry it.
pub fn apply_maximize_exit_placements(
    placements: &[MaximizeExitPlacement],
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport::default();
    for placement in placements {
        let window_id = placement.window_id;
        let effect = LayoutEffect::from_state(&placement.state);
        let from = memory
            .last_applied
            .get(&window_id)
            .map(|effect| effect.frame());
        let transition = InstantTransition.transition(from, effect.frame());
        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteIntent {
                title: None,
                kind: TransitionKind::Instant,
            },
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let status = match result {
            Ok(()) => {
                report.accepted_windows.push(window_id);
                memory.record_applied(window_id, effect);
                LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        };
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status,
        });
    }
    report
}

/// A settled layout pass with an injectable transition policy. Construct this
/// when a caller needs a policy other than the default instant strategy.
pub struct LayoutPass<'a> {
    tree: &'a ContainerTree,
    screen_bounds: Rect,
    desktop: &'a dyn WindowReading,
    writer: &'a dyn WindowWriting,
    diagnostics: &'a dyn DiagnosticsReporting,
    standins: &'a mut dyn StandInPresenter,
    transition_policy: &'a dyn TransitionPolicy,
}

impl<'a> LayoutPass<'a> {
    pub fn new(
        tree: &'a ContainerTree,
        screen_bounds: Rect,
        desktop: &'a dyn WindowReading,
        writer: &'a dyn WindowWriting,
        diagnostics: &'a dyn DiagnosticsReporting,
        standins: &'a mut dyn StandInPresenter,
        transition_policy: &'a dyn TransitionPolicy,
    ) -> Self {
        Self {
            tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
            transition_policy,
        }
    }

    pub fn apply(self, memory: &mut LayoutMemory) -> LayoutPassReport {
        let Self {
            tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
            transition_policy,
        } = self;
        let diff = preview_settled_layout(
            tree,
            screen_bounds,
            desktop,
            diagnostics,
            memory,
            transition_policy,
            // The plain pass never arms a tween exemption itself, but the
            // memory may still carry one an earlier animation-intent write
            // armed: the cross-check delay applies to this pass too, so it
            // needs the same clock the daemon-owned passes stamp.
            Instant::now(),
        );
        // The plain pass has no animation of its own: its landing runs the
        // instant presentation (ADR-0042 — the event path itself).
        let facts = PassFacts {
            origin: crate::PassOrigin::Background,
            screen_bounds,
            offscreen_corner: tree.config.offscreen_corner,
        };
        apply_settled_preview(diff, writer, diagnostics, standins, memory, facts)
    }
}

/// The window facts and ports for one transient Maximize pass.
pub struct MaximizeLayoutContext<'a> {
    pub window_ids: &'a [WindowId],
    pub target: WindowId,
    pub screen_bounds: Rect,
    pub config: &'a LayoutConfig,
    pub desktop: &'a dyn WindowReading,
    pub writer: &'a dyn WindowWriting,
    pub diagnostics: &'a dyn DiagnosticsReporting,
    /// Frames of newly parked windows, captured before their first offscreen
    /// write so exit can restore them. Existing entries are left alone to keep
    /// dirty retries idempotent.
    pub parked_return_frames: &'a mut BTreeMap<WindowId, Rect>,
}

/// The frame a maximized window targets: `visible_frame` inset by `ring` on
/// every side.
///
/// The ring is the strip the Underlay draws the `maximized` border in, so the
/// border stays visible below the real window (ADR-0038 §6). A ring wider than
/// half the display collapses to the smallest usable rect instead of producing
/// a negative size: the inset is clamped per axis and the origin stays centred.
pub fn maximize_target_rect(visible_frame: Rect, ring: f64) -> Rect {
    let half_width = (visible_frame.size.width / 2.0).max(0.0);
    let half_height = (visible_frame.size.height / 2.0).max(0.0);
    // `f64::max` maps a NaN ring to 0.0; a negative one is not a wider ring.
    let ring = ring.max(0.0);
    let inset_x = ring.min(half_width);
    let inset_y = ring.min(half_height);
    Rect::new(
        visible_frame.origin.x + inset_x,
        visible_frame.origin.y + inset_y,
        (visible_frame.size.width - inset_x * 2.0).max(0.0),
        (visible_frame.size.height - inset_y * 2.0).max(0.0),
    )
}

/// Apply a transient Maximize pass. The target alone owns the visible frame
/// inset by the ring; every other managed window is parked at the configured
/// offscreen corner without a stand-in. The caller supplies the ids from the
/// same Known Space and the return-frame map that survives until Maximize
/// exits.
pub fn apply_maximize_layout(
    context: MaximizeLayoutContext<'_>,
    memory: &mut LayoutMemory,
    standins: &mut dyn StandInPresenter,
) -> LayoutPassReport {
    let MaximizeLayoutContext {
        window_ids,
        target,
        screen_bounds,
        config,
        desktop,
        writer,
        diagnostics,
        parked_return_frames,
    } = context;
    let mut report = LayoutPassReport::default();
    let mut effects = Vec::with_capacity(window_ids.len());
    let mut live_frames = BTreeMap::new();

    for window_id in window_ids.iter().filter(|window_id| **window_id != target) {
        let live = match desktop.live_window(*window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                report.window_results.push(LayoutWindowReport {
                    window_id: *window_id,
                    transition: InstantTransition.transition(None, screen_bounds),
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
                report.skipped += 1;
                continue;
            }
            Err(error) => {
                report_error(
                    diagnostics,
                    "window facts unreadable",
                    *window_id,
                    error.to_string(),
                    None,
                    &mut report,
                );
                report.unreadable_windows.push(*window_id);
                continue;
            }
        };
        if crate::maximize_window_disposition(&live)
            == crate::MaximizeWindowDisposition::LeaveVisible
        {
            report.window_results.push(LayoutWindowReport {
                window_id: *window_id,
                transition: InstantTransition.transition(None, live.frame.unwrap_or(screen_bounds)),
                status: LayoutWindowStatus::Skipped(
                    LayoutWindowReason::MaximizeWindowPassedThrough,
                ),
            });
            report.skipped += 1;
            continue;
        }
        if let Some(frame) = live.frame {
            parked_return_frames.entry(*window_id).or_insert(frame);
        }
        live_frames.insert(*window_id, live.frame);
        let size = live
            .frame
            .map(|frame| frame.size)
            .unwrap_or(screen_bounds.size);
        let offscreen_rect = calculate_offscreen_rect(size, screen_bounds, config.offscreen_corner);
        effects.push((
            *window_id,
            LayoutEffect::ParkedRealWindow { offscreen_rect },
        ));
    }
    let target_previous_effect_frame = memory
        .last_applied
        .get(&target)
        .map(|effect| effect.frame());
    // The target leaves the ring uncovered so the Underlay's `maximized`
    // border is visible below it. `screen_bounds` still owns parking, the
    // visibility check and the returned frames.
    let target_rect = maximize_target_rect(screen_bounds, config.space_padding.largest_inset());
    effects.insert(0, (target, LayoutEffect::PlaceRealWindow(target_rect)));

    let target_was_proxy = memory.has_standin_proxy(target);

    for (window_id, effect) in effects {
        let live_frame = if window_id == target {
            target_previous_effect_frame
        } else {
            live_frames.get(&window_id).copied().flatten()
        };
        let last_applied = memory.last_applied.get(&window_id).copied();
        let transition = InstantTransition.transition(live_frame, effect.frame());
        let already_applied = last_applied == Some(effect);

        if window_id == target && target_was_proxy && last_applied.is_some() {
            standins.reveal_real(target);
            prepare_effect(target, effect, standins);
            report.writes += 1;
            report.written_windows.push(target);
            let result = write_effect(
                target,
                effect,
                WriteIntent {
                    title: None,
                    kind: transition.kind,
                },
                writer,
                diagnostics,
                &mut report,
            );
            match result {
                Ok(()) => {
                    report.accepted_windows.push(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report_standin_dismissal(&mut report, target);
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Written(if last_applied == Some(effect) {
                            LayoutWindowReason::GeometryMismatch
                        } else if last_applied.is_some() {
                            LayoutWindowReason::TargetChanged
                        } else {
                            LayoutWindowReason::InitialTarget
                        }),
                    });
                }
                Err(error) => {
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    });
                }
            }
            continue;
        }

        let in_place_now = in_place(effect, live_frame);

        if in_place_now {
            if !already_applied {
                prepare_effect(window_id, effect, standins);
                finish_effect(window_id, effect, standins);
            }
            memory.clear_mismatch(window_id);
            memory.reaffirm_applied(window_id, effect);
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }

        let reason = if already_applied {
            match handle_mismatch(
                memory,
                window_id,
                effect,
                live_frame,
                MismatchReport {
                    diagnostics,
                    limits: None,
                    transition,
                },
                &mut report,
            ) {
                MismatchOutcome::Retry(reason) => reason,
                MismatchOutcome::Clamped => continue,
            }
        } else {
            memory.clear_mismatch(window_id);
            if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            }
        };

        report.writes += 1;
        report.written_windows.push(window_id);
        let result = apply_effect(
            window_id,
            WriteIntent {
                title: None,
                kind: TransitionKind::Instant,
            },
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let accepted = result.is_ok();
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status: match result {
                Ok(()) => {
                    report.accepted_windows.push(window_id);
                    LayoutWindowStatus::Written(reason)
                }
                Err(error) => LayoutWindowStatus::Rejected {
                    reason: LayoutWindowReason::WriteRefused,
                    error: error.to_string(),
                },
            },
        });
        if accepted {
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, effect.frame());
        }
    }

    report
}

/// The settled pass with the presentation strategy (ADR-0042): one preview
/// traversal, then a landing that hands changed windows over to the chosen
/// [`LayoutPresentation`] instead of writing them. Pass
/// [`InstantPresentation`] for the plain instant path.
// The pass signature plus the strategy; the same list the plain pass carried,
// two parameters longer (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn apply_settled_layout_with_transitions(
    tree: &ContainerTree,
    facts: PassFacts,
    desktop: &dyn WindowReading,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    now: Instant,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let policy = OnScreenTransitionPolicy::new();
    let diff = preview_settled_layout(
        tree,
        facts.screen_bounds,
        desktop,
        diagnostics,
        memory,
        &policy,
        now,
    );
    apply_settled_preview_with_transitions(
        diff,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
    )
}

/// What a settled pass decided to do with one leaf window, derived before any
/// write happens. Decision and execution are the two halves of the settled
/// path: the preview reads the live facts and produces this diff, the landing
/// executes it (#117 ticket 01). ADR-0006's effect-skip and `last_applied`
/// semantics are unchanged — the landing performs the same writes, in the
/// same order, the pre-split pass issued.
#[derive(Debug, Clone, PartialEq)]
pub enum SettledDiffAction {
    /// Write the target effect through the real-window writer: the settled
    /// diff's write sink.
    Write {
        title: Option<String>,
        reason: LayoutWindowReason,
        /// Present when the write retries a frame mismatch the memory has
        /// already counted: the landing reports the retry context first.
        mismatch_retry: Option<MismatchRetryContext>,
    },
    /// The live frame already matches the target: no write this pass. The
    /// stand-in settle (prepare + finish) still runs while Layout Memory has
    /// not recorded this effect.
    SettleInPlace {
        needs_standin_settle: bool,
        state_label: &'static str,
    },
    /// No write, no presentation: the window was absent when its facts were
    /// read.
    Unavailable,
    /// No write, no presentation: the window's live facts could not be read.
    Unreadable,
    /// No write: the same target and the same readback have survived the
    /// bounded retry, so the application is clamping the write.
    Clamped {
        context: MismatchRetryContext,
        first_report: bool,
    },
}

/// The per-pass facts one stalled-write diagnostic reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MismatchRetryContext {
    pub streak: usize,
    pub live_frame: Option<Rect>,
    pub limits: Option<WindowLimits>,
}

/// One leaf window's outcome from a settled pass. Same diff form as
/// [`InteractivePreviewEntry`] — target effect, from→to transition, changed —
/// plus the settled-only action the freshly read live facts produced.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreviewEntry {
    pub window_id: WindowId,
    pub effect: LayoutEffect,
    pub transition: FrameTransition,
    pub changed: bool,
    pub had_previous: bool,
    pub action: SettledDiffAction,
}

/// The settled path's diff: what one settled pass would do, decided in one
/// traversal before anything is written. The landing ([`apply_settled_preview`])
/// is the write sink; a presentation sink consumes the same entries (ADR-0041,
/// ticket 02 onward).
#[derive(Debug, Clone, PartialEq)]
pub struct SettledPreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<SettledPreviewEntry>,
    /// Fact-read diagnostics the preview already reported (unreadable live
    /// facts, unreadable size limits). The landing adds this to
    /// `report.errors` so the count stays one per emitted diagnostic.
    pub fact_read_errors: usize,
}

/// The effect a leaf with no readable facts projects: the same unconstrained
/// fallback evaluation the pass reports for it. A window whose facts cannot be
/// read has no readable `from`, so its transition starts from `None`.
fn unavailable_fallback_effect(
    container_rect: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
) -> LayoutEffect {
    LayoutEffect::from_state(&evaluate_window_state_with_frame(
        WindowLimits::unconstrained(),
        None,
        container_rect,
        screen_bounds,
        config,
    ))
}

fn settled_entry(
    window_id: WindowId,
    from: Option<Rect>,
    effect: LayoutEffect,
    previous: Option<LayoutEffect>,
    transition_policy: &dyn TransitionPolicy,
    action: SettledDiffAction,
) -> SettledPreviewEntry {
    let (transition, changed, had_previous) =
        diff_fields(from, effect, previous, transition_policy);
    SettledPreviewEntry {
        window_id,
        effect,
        transition,
        changed,
        had_previous,
        action,
    }
}

/// Compute what one settled pass would do, without doing any of it. Unlike
/// the interactive preview this traversal reads the window's live facts and
/// records them in Layout Memory — that read is the settled pass's job — but
/// it never writes a window and never touches a stand-in. The landing applies
/// the decided entries through `WindowWriting`; the presentation sink (ticket
/// 02 onward) feeds the same entries to the stand-in presenter.
pub fn preview_settled_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    diagnostics: &dyn DiagnosticsReporting,
    memory: &mut LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
    now: Instant,
) -> SettledPreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    let mut fact_read_errors = 0usize;
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();

        let live = match desktop.live_window(window_id) {
            Ok(Some(live)) => live,
            Ok(None) => {
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    transition_policy,
                    SettledDiffAction::Unavailable,
                ));
                continue;
            }
            Err(error) => {
                emit_window_error(
                    diagnostics,
                    "window facts unreadable",
                    window_id,
                    error.to_string(),
                    None,
                );
                fact_read_errors += 1;
                let effect =
                    unavailable_fallback_effect(container_rect, screen_bounds, &tree.config);
                entries.push(settled_entry(
                    window_id,
                    None,
                    effect,
                    previous,
                    transition_policy,
                    SettledDiffAction::Unreadable,
                ));
                continue;
            }
        };
        let (limits, diagnostic_limits) = match desktop.size_limits(window_id) {
            Ok(limits) => {
                memory.record_window_facts(window_id, limits, live.frame);
                (limits, Some(limits))
            }
            Err(error) => {
                emit_window_error(
                    diagnostics,
                    "window limits unreadable",
                    window_id,
                    error.to_string(),
                    live.title.as_deref(),
                );
                fact_read_errors += 1;
                (WindowLimits::unconstrained(), None)
            }
        };
        let state = evaluate_window_state_with_frame(
            limits,
            live.frame,
            container_rect,
            screen_bounds,
            &tree.config,
        );
        let effect = LayoutEffect::from_state(&state);
        let already_applied = previous == Some(effect);
        // A window this engine wrote and the snapshot already claims in place
        // is exactly the window whose write the application may have silently
        // refused: the AX snapshot echoes the requested frame the moment the
        // write is accepted, whether or not the window moved, so judging the
        // echo alone lets a refused write read back "settled" forever
        // (engineering rule 5; diag-131b: a Chrome window sat at its pre-write
        // frame for minutes while every pass skipped it). The WindowServer
        // frame is the compositor's truth, readable without an AX snapshot
        // generation, so a written window settles only when that frame agrees
        // too; a contradiction is judged by the compositor's frame and flows
        // into the bounded mismatch retry below with its visible diagnostics.
        // An unreadable compositor frame is a missing fact, not a refusal
        // (ADR-0032): the pass keeps judging by the snapshot, and a window
        // this engine did not write has no echo to distrust at all.
        let compositor_frame =
            if already_applied && memory.compositor_check_due(window_id, effect, now) {
                desktop.window_server_frame(window_id)
            } else {
                None
            };
        let (in_place_now, readback) = match compositor_frame {
            Some(frame) if !in_place(effect, Some(frame)) => (false, Some(frame)),
            _ => (in_place(effect, live.frame), live.frame),
        };

        if in_place_now {
            memory.clear_mismatch(window_id);
            memory.reaffirm_applied(window_id, effect);
            if compositor_frame.is_some() {
                memory.confirm_compositor(window_id, effect);
            }
            entries.push(settled_entry(
                window_id,
                readback,
                effect,
                previous,
                transition_policy,
                SettledDiffAction::SettleInPlace {
                    needs_standin_settle: !already_applied,
                    state_label: state.label(),
                },
            ));
            continue;
        }

        let (reason, mismatch_retry) = if already_applied {
            match memory.record_mismatch(window_id, effect, readback) {
                MismatchProgress::Retry { streak } => (
                    LayoutWindowReason::GeometryMismatch,
                    Some(MismatchRetryContext {
                        streak,
                        live_frame: readback,
                        limits: diagnostic_limits,
                    }),
                ),
                MismatchProgress::Clamped { streak, first } => {
                    entries.push(settled_entry(
                        window_id,
                        readback,
                        effect,
                        previous,
                        transition_policy,
                        SettledDiffAction::Clamped {
                            context: MismatchRetryContext {
                                streak,
                                live_frame: readback,
                                limits: diagnostic_limits,
                            },
                            first_report: first,
                        },
                    ));
                    continue;
                }
            }
        } else {
            memory.clear_mismatch(window_id);
            let reason = if previous.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            (reason, None)
        };

        entries.push(settled_entry(
            window_id,
            readback,
            effect,
            previous,
            transition_policy,
            SettledDiffAction::Write {
                title: live.title.clone(),
                reason,
                mismatch_retry,
            },
        ));
    }
    SettledPreview {
        layouts,
        entries,
        fact_read_errors,
    }
}

/// One window a settled pass handed to the transition layer (ADR-0041,
/// ticket 02). The daemon begins (or re-targets) this window's timeline and
/// presents every animated frame through the stand-in presenter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionBegin {
    pub window_id: WindowId,
    /// Where the animation starts: the live frame for a newly covered
    /// window, the stand-in's current rect for a re-targeted one.
    pub from: Rect,
    /// The target effect the landing writes once the timeline finishes.
    pub effect: LayoutEffect,
}

/// What one already-animating window contributes to the next settled pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionHold {
    /// The rect the window's stand-in shows at this tick.
    pub current_rect: Rect,
    /// The rect the running timeline ends on.
    pub target: Rect,
}

/// The transition mechanism's decision body (ADR-0042): how one changed
/// window is presented under the daemon's `TimelineAnim` strategy. The
/// branches are the pre-strategy decision verbatim — the `TimelineAnim`
/// implementation derives `may_begin` from the pass origin and looks the
/// hold up in its own scheduler; the `InstantPresentation` strategy never
/// reaches here, which is what makes an off switch structurally off.
pub fn transition_decision(
    effect: LayoutEffect,
    transition_from: Option<Rect>,
    hold: Option<TransitionHold>,
    may_begin: bool,
    screen_bounds: Rect,
) -> PresentationDecision {
    let LayoutEffect::PlaceRealWindow(to) = effect else {
        // A park or proxy effect is its own presentation state with its own
        // cover-first semantics (`prepare_effect`); it never tweens.
        return PresentationDecision::Write;
    };
    if let Some(hold) = hold {
        if hold.target == to {
            PresentationDecision::Hold
        } else {
            PresentationDecision::Begin {
                from: hold.current_rect,
                running: true,
            }
        }
    } else {
        // App-side frame animation is retired (ticket 08, ADR-0041 decision
        // 5), so the only animation this transition can join is the stand-in
        // timeline owned by `layoutTransitionAnimation`. The tiled write path
        // is unconditionally instant, so the remaining gate is whether that
        // stand-in timeline may begin on-screen.
        let on_screen = |frame: Rect| crate::restore::frame_is_visible(frame, &[screen_bounds]);
        // Invariant: `transition_from.is_some_and(on_screen)` in the branch
        // condition guarantees `transition_from` is `Some` inside it.
        #[allow(clippy::unwrap_used)]
        if may_begin && on_screen(to) && transition_from.is_some_and(on_screen) {
            PresentationDecision::Begin {
                from: transition_from.unwrap(),
                running: false,
            }
        } else {
            PresentationDecision::Write
        }
    }
}

/// Land a settled preview's decisions through the real-window writer. This is
/// the settled diff's instant-write sink: the presentation sink (ticket 02
/// onward) consumes the same entries. The write sequence is the preview's
/// entry order — exactly the sequence the pre-split pass issued — and the
/// stand-in prepare/finish of every window still brackets that window's own
/// write. Internal convenience over
/// [`apply_settled_preview_with_transitions`] with the instant presentation;
/// callers with a presentation strategy use that entry directly.
fn apply_settled_preview(
    preview: SettledPreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    facts: PassFacts,
) -> LayoutPassReport {
    apply_settled_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        &mut InstantPresentation,
        facts,
    )
    .0
}

/// [`apply_settled_preview`] with the presentation strategy: changed windows
/// the strategy hands to its animation state are covered and parked instead
/// of written, and the caller receives the `TransitionBegin`s to hand back
/// through [`LayoutPresentation::began`].
/// One ordinary write for a changed settled window (ADR-0044 §1): the
/// size→pos→size protocol is unchanged — only the write intent differs. An
/// `Animated` intent leaves the enhanced-UI no-animation guard off so the
/// application tweens the frame over its measured bound, and stamps the
/// report's transition kind so the engine host arms the bounded
/// reconciliation exemption around the tween (ADR-0044 §4).
#[allow(clippy::too_many_arguments)]
fn write_changed_window(
    window_id: WindowId,
    effect: LayoutEffect,
    title: Option<&str>,
    reason: LayoutWindowReason,
    mismatch_retry: Option<MismatchRetryContext>,
    transition: FrameTransition,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) {
    if let Some(mismatch) = mismatch_retry {
        report_frame_mismatch(
            diagnostics,
            window_id,
            effect,
            mismatch.live_frame,
            mismatch.limits,
            mismatch.streak,
            report,
        );
    }
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = apply_effect(
        window_id,
        WriteIntent {
            title,
            kind: transition.kind,
        },
        effect,
        writer,
        diagnostics,
        standins,
        report,
    );
    let accepted = result.is_ok();
    let status = match result {
        Ok(()) => {
            report.accepted_windows.push(window_id);
            LayoutWindowStatus::Written(reason)
        }
        Err(error) => LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: error.to_string(),
        },
    };
    report.window_results.push(LayoutWindowReport {
        window_id,
        transition,
        status,
    });
    // The gate reads the remembered effect the preview saw: the landing has
    // not touched this window's record yet.
    let keeps_parked_proxy =
        !accepted && memory.parks_real_window(window_id) && !effect.parks_real_window();
    if !keeps_parked_proxy {
        memory.record_applied(window_id, effect);
    }
}

pub fn apply_settled_preview_with_transitions(
    preview: SettledPreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };
    report.errors += preview.fact_read_errors;
    let mut begins = Vec::new();
    // The still-present real-window frames this pass read (ADR-0044 §1):
    // entries whose effect keeps the real window visible, at their live
    // frames. Parked and proxy entries leave the screen and hold no frame
    // that can collide.
    let present = PresentFrames::from_iter(preview.entries.iter().filter_map(|entry| {
        match (entry.effect, entry.transition.from) {
            (LayoutEffect::PlaceRealWindow(_), Some(from)) => Some((entry.window_id, from)),
            _ => None,
        }
    }));

    for entry in preview.entries {
        let SettledPreviewEntry {
            window_id,
            effect,
            transition,
            changed: _,
            had_previous: _,
            action,
        } = entry;
        match action {
            SettledDiffAction::Write {
                title,
                reason,
                mismatch_retry,
            } => match presentation.decide(window_id, effect, transition.from, &facts, &present) {
                PresentationDecision::Hold => {
                    // The window is animating toward this same target;
                    // writing it would fight its stand-in's timeline. The
                    // write happens when the timeline finishes.
                    report.skipped += 1;
                    report.window_results.push(LayoutWindowReport {
                        window_id,
                        transition,
                        status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                    });
                }
                PresentationDecision::Begin { from, running } => {
                    if !running {
                        // ADR-0021 enter order: cover first, then park once,
                        // so the cover may leave the old rect without
                        // exposing the real window (ticket 07 semantics
                        // generalized to command transitions).
                        let to = effect.frame();
                        let aspect = if to.size.height > 0.0 {
                            to.size.width / to.size.height
                        } else {
                            1.0
                        };
                        standins.present(window_id, from, StandInContent::Snapshot(None));
                        standins.register_snapshot(
                            window_id,
                            SnapshotTarget {
                                target_aspect_ratio: aspect,
                                best_capture_size: to.size,
                            },
                        );
                        let park_at = calculate_offscreen_rect(
                            from.size,
                            facts.screen_bounds,
                            facts.offscreen_corner,
                        );
                        match writer.park(window_id, park_at) {
                            Ok(()) => {
                                begins.push(TransitionBegin {
                                    window_id,
                                    from,
                                    effect,
                                });
                            }
                            Err(error) => {
                                // The cover stays over the window where it
                                // is; no timeline starts, and the next
                                // reconcile converges the container.
                                emit_window_error(
                                    diagnostics,
                                    "transition park write refused",
                                    window_id,
                                    error.to_string(),
                                    title.as_deref(),
                                );
                                report.errors += 1;
                            }
                        }
                    } else {
                        // Already animating toward a new target: re-target
                        // from the stand-in's current rect without parking
                        // again — the real window is already offscreen.
                        begins.push(TransitionBegin {
                            window_id,
                            from,
                            effect,
                        });
                    }
                }
                PresentationDecision::Write => {
                    write_changed_window(
                        window_id,
                        effect,
                        title.as_deref(),
                        reason,
                        mismatch_retry,
                        transition,
                        writer,
                        diagnostics,
                        standins,
                        memory,
                        &mut report,
                    );
                }
                PresentationDecision::WriteAnimated => {
                    // ADR-0044 §1: the same ordinary write with animation
                    // intent — the platform leaves the enhanced-UI guard off
                    // so the application tweens, and the stamped transition
                    // kind arms the bounded reconciliation exemption
                    // (ADR-0044 §4) in the engine host.
                    write_changed_window(
                        window_id,
                        effect,
                        title.as_deref(),
                        reason,
                        mismatch_retry,
                        FrameTransition {
                            kind: TransitionKind::Animated,
                            ..transition
                        },
                        writer,
                        diagnostics,
                        standins,
                        memory,
                        &mut report,
                    );
                }
            },
            SettledDiffAction::SettleInPlace {
                needs_standin_settle,
                state_label,
            } => {
                if needs_standin_settle {
                    prepare_effect(window_id, effect, standins);
                    finish_effect(window_id, effect, standins);
                }
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                });
                if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), "already in place".into());
                    fields.insert("state".into(), state_label.into());
                    diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Debug,
                        "window left alone",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
            SettledDiffAction::Unavailable => {
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
            }
            SettledDiffAction::Unreadable => {
                report.skipped += 1;
                report.unreadable_windows.push(window_id);
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable),
                });
            }
            SettledDiffAction::Clamped {
                context,
                first_report,
            } => {
                if first_report {
                    report_clamped(
                        diagnostics,
                        window_id,
                        effect,
                        context.live_frame,
                        context.limits,
                        context.streak,
                        &mut report,
                    );
                }
                report.skipped += 1;
                report.clamped_windows.push(window_id);
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::ApplicationClamped),
                });
            }
        }
    }
    (report, begins)
}

/// Land one finished transition timeline: the two-leg write — resize at the
/// offscreen anchor, then one placement (ticket 08 semantics, the same legs
/// `ParkedLandingWriter` issues on the drag path) — followed by the stand-in
/// withdrawal (ADR-0021: write first, cover second).
///
/// Returns whether the write landed. A refusal keeps the cover up — it is the
/// only surface over the container — and leaves the remembered effect
/// untouched, so the next reconcile converges; the refusal and the retained
/// cover are both diagnosed, never silent (engineering rule 5).
// The two-leg landing's facts: window, effect, geometry, and the three
// ports it needs (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        LandingReach::Visible,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// [`land_transition_window`] for a window whose Space is no longer visible
/// (ticket 06): `AXWindows` does not list a background Space's windows, so
/// both legs go through the bounded off-Space locator. Everything else — the
/// two-leg order, the remembered effect, the cover-first withdrawal — is the
/// same landing, not a second mechanism.
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window_off_space(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        LandingReach::OffSpace,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// Which locator a landing's write legs use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandingReach {
    /// `AXWindows` enumerates the window (its Space is visible).
    Visible,
    /// The window belongs to a background Space: only the bounded off-Space
    /// locator can reach it.
    OffSpace,
}

impl LandingReach {
    fn write(
        self,
        writer: &dyn WindowWriting,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), crate::WindowWriteError> {
        match self {
            // The park leg uses the interactive park (the same instant place
            // the visible path issues through `park`).
            Self::Visible => writer.park(window_id, frame),
            Self::OffSpace => writer.place_off_space_instant(window_id, frame, false),
        }
    }

    fn place(
        self,
        writer: &dyn WindowWriting,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), crate::WindowWriteError> {
        match self {
            Self::Visible => writer.place(window_id, frame, false),
            Self::OffSpace => writer.place_off_space_instant(window_id, frame, false),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn land_transition_window_with_reach(
    window_id: WindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    reach: LandingReach,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    let target = effect.frame();
    let resize_at = calculate_offscreen_rect(target.size, screen_bounds, offscreen_corner);
    let result = reach
        .write(writer, window_id, resize_at)
        .and_then(|()| reach.place(writer, window_id, target));
    match result {
        Ok(()) => {
            finish_effect(window_id, effect, standins);
            memory.record_applied(window_id, effect);
            true
        }
        Err(error) => {
            emit_window_error(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                None,
            );
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "transition landing retained until reconcile converges",
                fields,
                BTreeMap::new(),
            ));
            false
        }
    }
}

/// One running layout animation an external fact interrupted (ticket 06).
///
/// It lives here rather than beside [`LayoutPresentation`] on purpose: that
/// module's structural guard (ADR-0042 decision 3) forbids it from naming any
/// animation-machinery type, so the stateless `InstantPresentation` gains only
/// the no-op default of [`InterruptibleLayoutPresentation`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionInterruption {
    pub window_id: WindowId,
    /// The frame the real window showed before this animation first covered
    /// it, preserved across re-targets.
    pub origin: Rect,
    /// The newest target the interrupted animation would have landed on.
    pub target: Rect,
}

/// One running layout animation the pointer's follow clock takes over
/// (ticket 07).
///
/// The timeline leaves without landing: the Split Handle gesture owns the
/// [`LayoutPresentation`] plus the interrupt hand-back: a strategy that owns
/// timelines answers what the caller needs to resolve one of them before its
/// next tick — land on the newest target (ADR-0032, no rollback) or restore
/// the pre-animation frame when that write cannot be made. The default
/// answers `None`, so the stateless implementation carries no interruption
/// knowledge.
pub trait InterruptibleLayoutPresentation: LayoutPresentation {
    fn interrupt(&mut self, window_id: WindowId) -> Option<TransitionInterruption> {
        let _ = window_id;
        None
    }
}

impl InterruptibleLayoutPresentation for InstantPresentation {}

/// Apply tree geometry using only the previous layout effect projection. This
/// path is for continuous pointer interaction: it must not read live window
/// frames or constraints, and it never waits for AX readback.
pub fn apply_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let policy = OnScreenTransitionPolicy::new();
    apply_interactive_layout_with_policy(
        tree,
        screen_bounds,
        writer,
        diagnostics,
        standins,
        memory,
        &policy,
    )
}

/// One leaf window's outcome from the shared interactive geometry pass.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreviewEntry {
    pub window_id: WindowId,
    /// The effect an interactive landing would apply for this window, derived
    /// from the same cached facts the landing uses.
    pub effect: LayoutEffect,
    /// The transition an interactive landing would report for this window.
    pub transition: FrameTransition,
    /// Whether an interactive landing would write this window: its remembered
    /// effect differs from the preview effect.
    pub changed: bool,
    /// Whether the window had a remembered effect before this pass. The
    /// landing reports `TargetChanged` for a changed window with a previous
    /// effect and `InitialTarget` for one without.
    pub had_previous: bool,
}

/// The geometry part of an interactive pass, split from its write part: same
/// tree, same cached `LayoutMemory` constraints, same three-state evaluation
/// as [`apply_interactive_layout_with_policy`]. The traversal never writes a
/// window, never reads live window frames or constraints, never waits for AX
/// readback, and never touches memory (ADR-0014 §4 applies unchanged to the
/// preview path; ADR-0040 shares this pass between landing and drag preview).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<InteractivePreviewEntry>,
}

/// Compute what one interactive pass would do, without doing any of it. The
/// write target stays with the caller: the landing applies the changed
/// entries through `WindowWriting`, the drag preview feeds them to the
/// stand-in presenter instead.
pub fn preview_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    memory: &LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> InteractivePreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();
        let effect = if let Some(facts) = memory.window_facts(window_id) {
            let state = evaluate_window_state_with_frame(
                facts.limits,
                facts.live_frame,
                container_rect,
                screen_bounds,
                &tree.config,
            );
            LayoutEffect::from_state(&state)
        } else {
            match previous {
                Some(LayoutEffect::PlaceRealWindow(_)) | None => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::ParkedRealWindow { .. }) => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::SnapshotProxy {
                    offscreen_rect,
                    best_capture_size,
                    ..
                }) => LayoutEffect::SnapshotProxy {
                    proxy_rect: container_rect,
                    offscreen_rect,
                    target_aspect_ratio: if container_rect.size.height > 0.0 {
                        container_rect.size.width / container_rect.size.height
                    } else {
                        1.0
                    },
                    best_capture_size,
                },
            }
        };
        let (transition, changed, had_previous) = diff_fields(
            previous.map(LayoutEffect::frame),
            effect,
            previous,
            transition_policy,
        );
        entries.push(InteractivePreviewEntry {
            window_id,
            effect,
            transition,
            changed,
            had_previous,
        });
    }
    InteractivePreview { layouts, entries }
}

pub fn apply_interactive_layout_with_policy(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> LayoutPassReport {
    let preview = preview_interactive_layout(tree, screen_bounds, memory, transition_policy);
    apply_interactive_preview(preview, writer, diagnostics, standins, memory)
}

/// The interactive pass with the presentation strategy (ADR-0042, ticket 04):
/// the command-entry landing whose changed windows may begin transition
/// timelines — the Slot Drag MouseUp swap's path. `write_through` names the
/// windows whose presentation the pointer gesture already owns (its follow
/// covers), which are written through the caller's writer — a `ParkedLandingWriter`
/// when the gesture parked them — and never begin a second animation.
// The pass signature plus the strategy and the follow-write set; the settled
// pass carries the same list plus one parameter (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_layout_with_presentation(
    tree: &ContainerTree,
    facts: PassFacts,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    transition_policy: &dyn TransitionPolicy,
    write_through: &BTreeSet<WindowId>,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let preview = preview_interactive_layout(tree, facts.screen_bounds, memory, transition_policy);
    apply_interactive_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
        write_through,
    )
}

/// Apply an interactive preview with the presentation strategy (ADR-0042,
/// ticket 04): a changed window the strategy hands over begins a transition
/// timeline instead of being written, exactly like the settled landing's
/// begin branch — cover first, one park, the caller hands the returned
/// [`TransitionBegin`]s back through [`LayoutPresentation::began`].
///
/// Windows in `write_through` are written at once without consulting the
/// strategy: their presentation clock is already owned by the pointer gesture
/// that covered and parked them (ADR-0040 follow mode), and the caller wraps
/// `writer` in the two-leg landing writer those windows need. Every other
/// branch is the plain [`apply_interactive_preview`] landing.
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_preview_with_transitions(
    preview: InteractivePreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
    write_through: &BTreeSet<WindowId>,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };
    let mut begins = Vec::new();
    // The still-present real-window frames this pass read (ADR-0044 §1),
    // same contract as the settled pass.
    let present = PresentFrames::from_iter(preview.entries.iter().filter_map(|entry| {
        match (entry.effect, entry.transition.from) {
            (LayoutEffect::PlaceRealWindow(_), Some(from)) => Some((entry.window_id, from)),
            _ => None,
        }
    }));

    for entry in preview.entries {
        let InteractivePreviewEntry {
            window_id,
            effect,
            transition,
            changed,
            had_previous,
        } = entry;
        if !changed {
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }
        if write_through.contains(&window_id) {
            write_interactive_entry(
                window_id,
                effect,
                transition,
                had_previous,
                writer,
                diagnostics,
                standins,
                memory,
                &mut report,
            );
            continue;
        }
        match presentation.decide(window_id, effect, transition.from, &facts, &present) {
            PresentationDecision::Write | PresentationDecision::WriteAnimated => {
                // The animation-intent decision (ADR-0044 §1) is a settled
                // reflow concept; the interactive pass keeps its own write
                // entry (drag-follow, ticket 03) and never sees the
                // WindowGone reroute that produces it.
                write_interactive_entry(
                    window_id,
                    effect,
                    transition,
                    had_previous,
                    writer,
                    diagnostics,
                    standins,
                    memory,
                    &mut report,
                );
            }
            PresentationDecision::Hold => {
                // The window animates toward this same target; its write
                // happens when the timeline finishes (the settled landing's
                // hold branch, ADR-0041 ticket 02).
                report.skipped += 1;
                report.window_results.push(LayoutWindowReport {
                    window_id,
                    transition,
                    status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                });
            }
            PresentationDecision::Begin { from, running } => {
                if running {
                    // Already animating toward a new target: re-target from
                    // the stand-in's current rect without parking again.
                    begins.push(TransitionBegin {
                        window_id,
                        from,
                        effect,
                    });
                    report.skipped += 1;
                    report.window_results.push(LayoutWindowReport {
                        window_id,
                        transition,
                        status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
                    });
                    continue;
                }
                // ADR-0021 enter order: cover first, then park once, so the
                // cover may leave the old rect without exposing the real
                // window (ticket 07 semantics).
                let to = effect.frame();
                let aspect = if to.size.height > 0.0 {
                    to.size.width / to.size.height
                } else {
                    1.0
                };
                standins.present(window_id, from, StandInContent::Snapshot(None));
                standins.register_snapshot(
                    window_id,
                    SnapshotTarget {
                        target_aspect_ratio: aspect,
                        best_capture_size: to.size,
                    },
                );
                let park_at = calculate_offscreen_rect(
                    from.size,
                    facts.screen_bounds,
                    facts.offscreen_corner,
                );
                match writer.park(window_id, park_at) {
                    Ok(()) => {
                        begins.push(TransitionBegin {
                            window_id,
                            from,
                            effect,
                        });
                    }
                    Err(error) => {
                        // The cover stays over the window where it is; no
                        // timeline starts, and the next reconcile converges
                        // the container — the settled begin branch's refusal
                        // semantics, never silent (engineering rule 5).
                        report_error(
                            diagnostics,
                            "transition park write refused",
                            window_id,
                            error.to_string(),
                            None,
                            &mut report,
                        );
                    }
                }
            }
        }
    }
    (report, begins)
}

/// One interactive entry's instant write — the pre-strategy landing verbatim.
// Mirrors the interactive preview entry plus the three ports and the report
// it needs (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
fn write_interactive_entry(
    window_id: WindowId,
    effect: LayoutEffect,
    transition: FrameTransition,
    had_previous: bool,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) {
    report.writes += 1;
    report.written_windows.push(window_id);
    let result = apply_effect(
        window_id,
        WriteIntent {
            title: None,
            kind: transition.kind,
        },
        effect,
        writer,
        diagnostics,
        standins,
        report,
    );
    let accepted = result.is_ok();
    let status = match result {
        Ok(()) => {
            report.accepted_windows.push(window_id);
            LayoutWindowStatus::Written(if had_previous {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            })
        }
        Err(error) => LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: error.to_string(),
        },
    };
    report.window_results.push(LayoutWindowReport {
        window_id,
        transition,
        status,
    });
    if accepted {
        memory.record_applied(window_id, effect);
        memory.record_live_frame(window_id, effect.frame());
    }
}

/// Land a preview's changed entries through the real-window writer. This is
/// the interactive landing's only write target; the drag preview consumes the
/// same entries through the stand-in presenter instead (ADR-0040).
fn apply_interactive_preview(
    preview: InteractivePreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let mut report = LayoutPassReport {
        layouts: preview.layouts,
        ..LayoutPassReport::default()
    };

    for entry in preview.entries {
        if !entry.changed {
            report.skipped += 1;
            report.window_results.push(LayoutWindowReport {
                window_id: entry.window_id,
                transition: entry.transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget),
            });
            continue;
        }
        report.writes += 1;
        report.written_windows.push(entry.window_id);
        let result = apply_effect(
            entry.window_id,
            WriteIntent {
                title: None,
                kind: entry.transition.kind,
            },
            entry.effect,
            writer,
            diagnostics,
            standins,
            &mut report,
        );
        let accepted = result.is_ok();
        let status = match result {
            Ok(()) => {
                report.accepted_windows.push(entry.window_id);
                LayoutWindowStatus::Written(if entry.had_previous {
                    LayoutWindowReason::TargetChanged
                } else {
                    LayoutWindowReason::InitialTarget
                })
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        };
        report.window_results.push(LayoutWindowReport {
            window_id: entry.window_id,
            transition: entry.transition,
            status,
        });
        if accepted {
            memory.record_applied(entry.window_id, entry.effect);
            memory.record_live_frame(entry.window_id, entry.effect.frame());
        }
    }
    report
}

#[cfg(test)]
mod tests;
