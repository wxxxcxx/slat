use super::apply::apply_settled_preview_confirming;
use super::preview::{preview_settled_layout, preview_settled_targets};
use crate::legacy::{
    DiagnosticsReporting, LayoutPresentation, LogicalWindowId, PassFacts, PresentationBegin, Rect,
    StandInPresenter, WindowReading, WindowWriting,
};
use slat_core::ContainerTree;
use slat_core::LayoutConfig;
use std::collections::HashMap;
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

/// Settled pass over an explicit target slot list (such as `Effect::Place`
/// declarations emitted by `slat-core::CoreMachine`), sharing the exact same
/// three-state evaluation, `WindowLimits` check, `LayoutMemory` reconciliation,
/// and ADR-0047 stand-in presentation pipeline.
#[allow(clippy::too_many_arguments)]
pub fn apply_settled_targets_with_transitions(
    targets: &[(LogicalWindowId, Rect)],
    config: &LayoutConfig,
    facts: PassFacts,
    desktop: &dyn WindowReading,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    now: Instant,
) -> (LayoutPassReport, Vec<PresentationBegin>) {
    let preview = preview_settled_targets(
        targets,
        HashMap::new(),
        config,
        facts.screen_bounds,
        desktop,
        diagnostics,
        memory,
        now,
    );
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
