//! The interactive pass's landing adapter.
//!
//! One preview traversal over the windows the command touched, then every
//! resolved [`LandingEntry`] is handed to the shared landing
//! (`super::super::apply`): the write sink, the begin leg, and the report
//! bookkeeping live there once.

use super::super::apply::{Commit, CommitPolicy, Landing, LandingEntry, SkipKind, land};
use super::super::reconcile::LayoutMemory;
use super::super::report::{LayoutPassReport, LayoutWindowReason};
use super::super::transitions::TransitionKind;
use super::super::transitions::route_input_limits;
use super::preview::{InteractivePreview, InteractivePreviewEntry};
use crate::{
    DiagnosticsReporting, LayoutPresentation, LogicalWindowId, PassFacts, PresentationBegin,
    PresentationDecision, StandInPresenter, WindowWriting, WriteAxes,
};
use std::collections::BTreeSet;

/// Apply an interactive preview with the presentation strategy (ADR-0042,
/// ticket 04): a changed window the strategy hands over begins a transition
/// timeline instead of being written, exactly like the settled landing's
/// begin branch — cover first, one park, the caller hands the returned
/// [`PresentationBegin`]s back through [`LayoutPresentation::began`].
///
/// Windows in `write_through` are written at once without consulting the
/// strategy: their presentation clock is already owned by the pointer gesture
/// that covered and parked them (ADR-0040 follow mode), and the caller wraps
/// `writer` in the two-leg landing writer those windows need. The write
/// itself is the shared landing's sink.
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_preview_with_transitions(
    preview: InteractivePreview,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    facts: PassFacts,
    write_through: &BTreeSet<LogicalWindowId>,
) -> (LayoutPassReport, Vec<PresentationBegin>) {
    let InteractivePreview {
        layouts,
        entries: preview_entries,
    } = preview;
    let entries = preview_entries
        .into_iter()
        .map(|entry| interactive_landing_entry(entry, presentation, &facts, memory, write_through))
        .collect();
    land(
        entries,
        layouts,
        0,
        writer,
        diagnostics,
        standins,
        memory,
        facts,
        CommitPolicy::interactive(),
    )
}

/// Map one interactive preview entry onto the shared landing vocabulary: an
/// unchanged window skips, a write-through window commits without the
/// strategy, and the rest follow the strategy's decision.
fn interactive_landing_entry(
    entry: InteractivePreviewEntry,
    presentation: &mut dyn LayoutPresentation,
    facts: &PassFacts,
    memory: &mut LayoutMemory,
    write_through: &BTreeSet<LogicalWindowId>,
) -> LandingEntry {
    let InteractivePreviewEntry {
        window_id,
        effect,
        mut transition,
        changed,
        had_previous,
    } = entry;
    let landing = if !changed {
        Landing::Skip(SkipKind::AlreadyAtTarget)
    } else if write_through.contains(&window_id) {
        Landing::Write(Commit {
            reason: commit_reason(had_previous),
            mismatch: None,
            axes: WriteAxes::Full,
        })
    } else {
        // The accommodation predicate (ADR-0044 §1, 2026-12-03 Amendment)
        // consults the window's own size limits; the interactive pass's
        // facts come from Layout Memory, and an unknown window stays
        // unconstrained (no readable fact can violate a write). The
        // resident identity and its unknown-min projection are the shared
        // route input builder's (the settled adapter's body).
        let resident = memory.has_standin_proxy(window_id);
        let route_limits = route_input_limits(memory, window_id, transition.from, resident);
        match presentation.decide(
            window_id,
            effect,
            transition.from,
            facts,
            route_limits,
            resident,
        ) {
            PresentationDecision::Write => Landing::Write(Commit {
                reason: commit_reason(had_previous),
                mismatch: None,
                axes: WriteAxes::Full,
            }),
            PresentationDecision::WriteAnimated => {
                // ADR-0044 §1: the direct-write path's animation intent. The
                // interactive pass reaches it exactly like the settled reflow
                // — the Split Handle release (ADR-0044 §6) and the Slot Drag
                // commit are user-driven, on-screen, and their targets fit
                // the windows' own limits. Stamp the same Animated kind the
                // settled adapter does so the engine's timeline interpolates
                // the frames with the application's own tween suppressed for
                // the timeline's duration (Item #166). Drag-follow windows are
                // written through before the strategy is consulted, so the
                // follow clock stays instant.
                transition.kind = TransitionKind::Animated;
                Landing::Write(Commit {
                    reason: commit_reason(had_previous),
                    mismatch: None,
                    axes: WriteAxes::Full,
                })
            }
            PresentationDecision::Hold => Landing::Hold,
            PresentationDecision::Begin { from, running } => Landing::Begin {
                from,
                running,
                skipped_report: true,
            },
        }
    };
    LandingEntry {
        window_id,
        effect,
        transition,
        title: None,
        landing,
    }
}

/// The interactive pass's written reason: a changed window with a previous
/// effect retargeted, one without has its first target.
fn commit_reason(had_previous: bool) -> LayoutWindowReason {
    if had_previous {
        LayoutWindowReason::TargetChanged
    } else {
        LayoutWindowReason::InitialTarget
    }
}
