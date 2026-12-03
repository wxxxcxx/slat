//! The settled reflow's landing adapter.
//!
//! One preview traversal, then every resolved [`LandingEntry`] is handed to
//! the shared landing (`super::super::apply`): the write sink, the begin
//! leg, and the report bookkeeping live there once.

use super::super::apply::{
    Commit, CommitPolicy, Landing, LandingEntry, MismatchRetry, SkipKind, land, present_frames,
};
use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;
use super::super::transitions::TransitionKind;
use super::preview::{
    MismatchRetryContext, SettledDiffAction, SettledPreview, SettledPreviewEntry,
};
use crate::{
    DiagnosticsReporting, LayoutPresentation, PassFacts, PresentFrames, PresentationBegin,
    PresentationDecision, StandInPresenter, WindowWriting,
};

/// The settled pass with the presentation strategy (ADR-0042): one preview
/// traversal, then a landing that hands changed windows over to the chosen
/// [`LayoutPresentation`] instead of writing them.
#[allow(clippy::too_many_arguments)]
pub fn apply_settled_preview_with_transitions(
    preview: SettledPreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
) -> (LayoutPassReport, Vec<PresentationBegin>) {
    let SettledPreview {
        entries: preview_entries,
        layouts,
        fact_read_errors,
    } = preview;
    // The still-present real-window frames this pass read (ADR-0044 §1):
    // entries whose effect keeps the real window visible, at their live
    // frames. Parked and proxy entries leave the screen and hold no frame
    // that can collide.
    let present = present_frames(
        preview_entries
            .iter()
            .map(|entry| (entry.window_id, entry.effect, entry.transition.from)),
    );
    let entries = preview_entries
        .into_iter()
        .map(|entry| settled_landing_entry(entry, presentation, &facts, &present))
        .collect();
    land(
        entries,
        layouts,
        fact_read_errors,
        writer,
        diagnostics,
        standins,
        memory,
        facts,
        CommitPolicy::settled_reflow(),
    )
}

/// Map one settled diff entry onto the shared landing vocabulary: the Write
/// action consults the presentation strategy, the other actions skip or
/// settle in place.
fn settled_landing_entry(
    entry: SettledPreviewEntry,
    presentation: &mut dyn LayoutPresentation,
    facts: &PassFacts,
    present: &PresentFrames,
) -> LandingEntry {
    let SettledPreviewEntry {
        window_id,
        effect,
        mut transition,
        action,
        ..
    } = entry;
    let (title, landing) = match action {
        SettledDiffAction::Write {
            title,
            reason,
            mismatch_retry,
        } => {
            let mismatch = mismatch_retry.map(
                |MismatchRetryContext {
                     streak,
                     live_frame,
                     limits,
                 }| MismatchRetry {
                    streak,
                    live_frame,
                    limits,
                },
            );
            let landing =
                match presentation.decide(window_id, effect, transition.from, facts, present) {
                    PresentationDecision::Hold => Landing::Hold,
                    PresentationDecision::Begin { from, running } => Landing::Begin {
                        from,
                        running,
                        skipped_report: false,
                    },
                    PresentationDecision::Write => Landing::Write(Commit { reason, mismatch }),
                    PresentationDecision::WriteAnimated => {
                        // ADR-0044 §1: the same ordinary write with animation
                        // intent — the platform leaves the enhanced-UI guard off
                        // so the application tweens, and the stamped transition
                        // kind arms the bounded reconciliation exemption
                        // (ADR-0044 §4) in the engine host.
                        transition.kind = TransitionKind::Animated;
                        Landing::Write(Commit { reason, mismatch })
                    }
                };
            (title, landing)
        }
        SettledDiffAction::SettleInPlace {
            needs_standin_settle,
            state_label,
        } => (
            None,
            Landing::SettleInPlace {
                needs_standin_settle,
                state_label,
            },
        ),
        SettledDiffAction::Unavailable => (
            None,
            Landing::Skip(SkipKind::WindowUnavailable { unreadable: false }),
        ),
        SettledDiffAction::Unreadable => (
            None,
            Landing::Skip(SkipKind::WindowUnavailable { unreadable: true }),
        ),
        SettledDiffAction::Clamped {
            context,
            first_report,
        } => (
            None,
            Landing::Skip(SkipKind::ApplicationClamped {
                retry: MismatchRetry {
                    streak: context.streak,
                    live_frame: context.live_frame,
                    limits: context.limits,
                },
                first_report,
            }),
        ),
    };
    LandingEntry {
        window_id,
        effect,
        transition,
        title,
        landing,
    }
}
