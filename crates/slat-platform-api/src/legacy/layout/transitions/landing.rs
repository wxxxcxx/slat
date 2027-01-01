use super::super::effect::{LayoutEffect, finish_effect, prepare_effect};
use super::super::reconcile::{LayoutMemory, LayoutMemoryExt, emit_window_error, report_error};
use super::super::report::LayoutPassReport;
use super::resident::{effect_landed, report_retained_standin};
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, StandInPresenter,
    WindowReading, WindowWriteError, WindowWriting, WriteIntent, ids::legacy_logical_to_surface,
};
use std::collections::BTreeMap;

/// Commit an already-parked window (`write_through` from a pointer gesture):
/// a fitting target emits one direct `Unpark` and withdraws the cover; a
/// `SnapshotProxy` keeps the existing park without a redundant park write.
#[allow(clippy::too_many_arguments)]
pub(in crate::legacy::layout) fn apply_already_parked_effect(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    title: Option<&str>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
    fade_out_ms: u32,
) -> Result<(), WindowWriteError> {
    match effect {
        LayoutEffect::PlaceRealWindow(target) => {
            let res = writer.write(
                legacy_logical_to_surface(window_id),
                WriteIntent::unpark(target),
            );
            if res.is_ok() {
                finish_effect(window_id, effect, standins, fade_out_ms);
            } else if let Err(ref error) = res {
                report_error(
                    diagnostics,
                    "window write refused",
                    window_id,
                    error.to_string(),
                    title,
                    report,
                );
            }
            res
        }
        LayoutEffect::SnapshotProxy { .. } => {
            prepare_effect(window_id, effect, standins);
            Ok(())
        }
        LayoutEffect::ParkedRealWindow { .. } => Ok(()),
    }
}

/// Land one finished transition timeline: one `Unpark` placement at the
/// target frame, followed by the stand-in withdrawal (ADR-0021: write first,
/// cover second).
///
/// Returns whether the write landed. A refusal keeps the cover up — it is the
/// only surface over the container — and leaves the remembered effect
/// untouched, so the next reconcile converges; the refusal and the retained
/// cover are both diagnosed, never silent (engineering rule 5).
// The landing's facts: window, effect, and the ports it needs (restore.rs
// precedent).
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    fade_out_ms: u32,
    reader: Option<&dyn WindowReading>,
) -> bool {
    let target = effect.frame();
    match writer.write(
        legacy_logical_to_surface(window_id),
        WriteIntent::unpark(target),
    ) {
        Ok(()) => {
            let from_proxy = matches!(effect, LayoutEffect::PlaceRealWindow(_))
                && memory.has_standin_proxy(window_id);
            if from_proxy && !effect_landed(reader, window_id, effect) {
                // AX acceptance is not proof of a clamped landing: keep the
                // proxy and its stand-in until a readback confirms the frame.
                if memory.record_landing_attempt(window_id, effect) {
                    report_retained_standin(
                        diagnostics,
                        window_id,
                        "stand-in retained; real window landing awaits confirmation",
                    );
                }
            } else {
                finish_effect(window_id, effect, standins, fade_out_ms);
                memory.record_applied(window_id, effect);
            }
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

/// [`land_transition_window`] for a window whose Space is no longer visible
/// (ticket 06): the same single `Unpark` landing and cover-first withdrawal,
/// reached through the caller's off-Space-capable writer.
pub fn land_transition_window_off_space(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    reader: Option<&dyn WindowReading>,
) -> bool {
    // Off-Space landing is not a visible restore: hide the cover at once.
    land_transition_window(
        window_id,
        effect,
        writer,
        diagnostics,
        standins,
        memory,
        0,
        reader,
    )
}
