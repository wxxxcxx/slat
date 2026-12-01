use super::super::containment::calculate_offscreen_rect;
use super::super::effect::{
    LayoutEffect, WriteIntent, apply_effect, finish_effect, prepare_effect,
};
use super::super::reconcile::{
    LayoutMemory, emit_window_error, report_clamped, report_frame_mismatch,
};
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
};
use super::super::transitions::{FrameTransition, TransitionBegin, TransitionKind};
use super::preview::{
    MismatchRetryContext, SettledDiffAction, SettledPreview, SettledPreviewEntry,
};
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, InstantPresentation,
    LayoutPresentation, PassFacts, PresentFrames, PresentationDecision, SnapshotTarget,
    StandInContent, StandInPresenter, WindowId, WindowWriting,
};
use std::collections::BTreeMap;

/// Land a settled preview's decisions through the real-window writer. This is
/// the settled diff's instant-write sink: the presentation sink (ticket 02
/// onward) consumes the same entries. The write sequence is the preview's
/// entry order — exactly the sequence the pre-split pass issued — and the
/// stand-in prepare/finish of every window still brackets that window's own
/// write. Internal convenience over
/// [`apply_settled_preview_with_transitions`] with the instant presentation;
/// callers with a presentation strategy use that entry directly.
pub(super) fn apply_settled_preview(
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
