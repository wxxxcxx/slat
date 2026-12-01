use super::super::containment::calculate_offscreen_rect;
use super::super::effect::{LayoutEffect, WriteIntent, apply_effect};
use super::super::reconcile::{LayoutMemory, report_error};
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
};
use super::super::transitions::{FrameTransition, TransitionBegin};
use super::preview::{InteractivePreview, InteractivePreviewEntry};
use crate::{
    DiagnosticsReporting, LayoutPresentation, PassFacts, PresentFrames, PresentationDecision,
    SnapshotTarget, StandInContent, StandInPresenter, WindowId, WindowWriting,
};
use std::collections::BTreeSet;

/// Apply an interactive preview with the presentation strategy (ADR-0042,
/// ticket 04): a changed window the strategy hands over begins a transition
/// timeline instead of being written, exactly like the settled landing's
/// begin branch — cover first, one park, the caller hands the returned
/// [`TransitionBegin`]s back through [`LayoutPresentation::began`].
///
/// Windows in `write_through` are written at once without consulting the
/// strategy: their presentation clock is already owned by the pointer gesture
/// that covered and parked them (ADR-0040 follow mode), and the caller wraps
/// `writer` in the two-leg landing writer those windows need. The decision
/// branches answer with the same write entry (`write_interactive_entry`)
/// the plain landing uses.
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
///
/// Strategy-free since the presentation split (ADR-0042): the plain instant
/// landing exists for the decision-level tests, which drive the preview
/// through the write sink directly.
#[cfg(test)]
pub(crate) fn apply_interactive_preview(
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
