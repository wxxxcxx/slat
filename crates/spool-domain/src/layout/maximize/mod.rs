mod exit_placements;
mod geometry;
mod transition;

use super::containment::calculate_offscreen_rect;
use super::effect::{
    LayoutEffect, WriteNote, apply_effect, finish_effect, prepare_effect, write_effect,
};
use super::reconcile::{
    LayoutMemory, MismatchOutcome, MismatchReport, handle_mismatch, in_place, report_error,
    report_standin_dismissal,
};
use super::report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
use super::transitions::{FrameTransition, TransitionKind};
use crate::{
    DiagnosticsReporting, LayoutConfig, Rect, StandInPresenter, WindowId, WindowReading,
    WindowWriting,
};
use std::collections::BTreeMap;

pub use exit_placements::{MaximizeExitPlacement, apply_maximize_exit_placements};
pub use geometry::{constrained_maximize_target_rect, maximize_target_rect};
use transition::{cover_visible_frame, maximize_transition};

/// The window facts and ports for one transient Maximize pass.
pub struct MaximizeLayoutContext<'a> {
    pub window_ids: &'a [WindowId],
    pub target: WindowId,
    /// Whether the Maximize record says a stand-in was covering the target
    /// when the mode began (`MaximizeState::target_was_proxy`).
    pub target_was_proxy: bool,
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
        target_was_proxy: record_was_proxy,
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
                    transition: FrameTransition::instant(None, screen_bounds),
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
                transition: FrameTransition::instant(None, live.frame.unwrap_or(screen_bounds)),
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
    let target_rect = geometry::target_rect_for(
        target,
        screen_bounds,
        config.space_padding.largest_inset(),
        desktop,
        diagnostics,
        memory,
        &mut report,
    );
    effects.insert(0, (target, LayoutEffect::PlaceRealWindow(target_rect)));

    // A target the mode began behind a cover is restored rather than
    // re-covered. The Maximize record is the entry truth; Layout Memory is the
    // retry truth, so a pass after the record was written still restores a
    // target it finds proxied. A target parked with no cover needs nothing
    // special: the ordinary placement already unparks it.
    let target_had_cover = record_was_proxy || memory.has_standin_proxy(target);

    for (window_id, effect) in effects {
        let live_frame = if window_id == target {
            target_previous_effect_frame
        } else {
            live_frames.get(&window_id).copied().flatten()
        };
        let last_applied = memory.last_applied.get(&window_id).copied();
        let transition = maximize_transition(
            config,
            memory,
            window_id,
            live_frame,
            effect.frame(),
            screen_bounds,
            matches!(effect, LayoutEffect::PlaceRealWindow(_)),
        );
        let already_applied = last_applied == Some(effect);

        // ADR-0023 Amendment §3, ADR-0044 §1/§5: a target the entry found
        // behind a stand-in is restored before it is enlarged, as two writes.
        //
        // 1. The lift leg ends the park: the real window is raised over its
        //    cover and written onto the cover's visible face. It stays
        //    `Instant` — the identity switch is the write the park contract
        //    keeps instant, and the cover itself lands from the engine loop's
        //    live-fact check, never from a Maximize pass an unreadable AX
        //    snapshot could delay.
        // 2. The enlarge leg then asks for the Maximize frame with the
        //    animation intent, starting from the visible face the lift just
        //    put the window on. Nothing waits for a landing in between: the
        //    second write only needs the first one's frame, which it knows.
        //
        // The record's flag lives for the whole mode, so the restore runs only
        // while the target still is not the remembered placement; afterwards
        // the ordinary in-place branch reports it settled instead of re-writing
        // an unmoved window.
        if window_id == target && target_had_cover && !already_applied {
            standins.reveal_real(target);
            prepare_effect(target, effect, standins);
            let reason = if last_applied.is_some() {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            };
            let lift_frame = cover_visible_frame(last_applied, target, standins);
            if let Some(lift) = lift_frame {
                report.writes += 1;
                report.written_windows.push(target);
                let lift_transition = FrameTransition::instant(live_frame, lift);
                match write_effect(
                    target,
                    LayoutEffect::PlaceRealWindow(lift),
                    WriteNote::whole_frame(None, TransitionKind::Instant),
                    writer,
                    diagnostics,
                    &mut report,
                ) {
                    Ok(()) => {
                        report.accepted_windows.push(target);
                        memory.record_live_frame(target, lift);
                        report.window_results.push(LayoutWindowReport {
                            window_id: target,
                            transition: lift_transition,
                            status: LayoutWindowStatus::Written(reason),
                        });
                    }
                    Err(error) => {
                        // The real window never moved, so the cover stays up
                        // (fail closed) and the next pass retries the restore.
                        report.window_results.push(LayoutWindowReport {
                            window_id: target,
                            transition: lift_transition,
                            status: LayoutWindowStatus::Rejected {
                                reason: LayoutWindowReason::WriteRefused,
                                error: error.to_string(),
                            },
                        });
                        continue;
                    }
                }
            }
            let enlarge_from = lift_frame.or(live_frame);
            let transition = maximize_transition(
                config,
                memory,
                target,
                enlarge_from,
                effect.frame(),
                screen_bounds,
                true,
            );
            report.writes += 1;
            report.written_windows.push(target);
            match write_effect(
                target,
                effect,
                WriteNote::whole_frame(None, transition.kind),
                writer,
                diagnostics,
                &mut report,
            ) {
                Ok(()) => {
                    report.accepted_windows.push(target);
                    memory.record_applied(target, effect);
                    memory.record_live_frame(target, effect.frame());
                    report_standin_dismissal(&mut report, target);
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Written(reason),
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
            WriteNote::whole_frame(None, transition.kind),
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
