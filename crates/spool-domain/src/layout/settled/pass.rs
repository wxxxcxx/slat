use super::apply::apply_settled_preview_confirming;
use super::preview::preview_settled_layout;
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutPresentation, PassFacts, PresentationBegin,
    StandInPresenter, WindowReading, WindowWriting,
};
use std::time::Instant;

use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;

/// The settled pass with the presentation strategy (ADR-0042): one preview
/// traversal, then a landing that hands changed windows over to the chosen
/// [`LayoutPresentation`] instead of writing them. Pass an
/// `InstantPresentation` for the plain instant path.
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
) -> (LayoutPassReport, Vec<PresentationBegin>) {
    let preview =
        preview_settled_layout(tree, facts.screen_bounds, desktop, diagnostics, memory, now);
    apply_settled_preview_confirming(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
        Some(desktop),
    )
}
