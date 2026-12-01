use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;
use super::super::transitions::TransitionBegin;
use super::apply::{apply_settled_preview, apply_settled_preview_with_transitions};
use super::preview::preview_settled_layout;
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutPresentation, PassFacts, Rect, StandInPresenter,
    WindowReading, WindowWriting,
};
use std::time::Instant;

/// A settled layout pass that writes every window instantly: the background
/// path's plain landing, without a presentation strategy (ADR-0042 — the
/// event path itself).
pub struct LayoutPass<'a> {
    tree: &'a ContainerTree,
    screen_bounds: Rect,
    desktop: &'a dyn WindowReading,
    writer: &'a dyn WindowWriting,
    diagnostics: &'a dyn DiagnosticsReporting,
    standins: &'a mut dyn StandInPresenter,
}

impl<'a> LayoutPass<'a> {
    pub fn new(
        tree: &'a ContainerTree,
        screen_bounds: Rect,
        desktop: &'a dyn WindowReading,
        writer: &'a dyn WindowWriting,
        diagnostics: &'a dyn DiagnosticsReporting,
        standins: &'a mut dyn StandInPresenter,
    ) -> Self {
        Self {
            tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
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
        } = self;
        let diff = preview_settled_layout(
            tree,
            screen_bounds,
            desktop,
            diagnostics,
            memory,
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
    let diff = preview_settled_layout(tree, facts.screen_bounds, desktop, diagnostics, memory, now);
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
