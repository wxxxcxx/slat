use super::containment::{WindowTileState, calculate_offscreen_rect};
use super::effect::{
    LayoutEffect, WriteIntent, apply_effect, finish_effect, prepare_effect, write_effect,
};
use super::reconcile::{
    LayoutMemory, MismatchOutcome, MismatchReport, handle_mismatch, in_place, report_error,
    report_standin_dismissal,
};
use super::report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
use super::transitions::{InstantTransition, TransitionKind, TransitionPolicy};
use crate::{
    DiagnosticsReporting, LayoutConfig, Rect, StandInPresenter, WindowId, WindowReading,
    WindowWriteError, WindowWriting,
};
use std::collections::BTreeMap;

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
