use super::super::containment::evaluate_window_state_with_frame;
use super::super::effect::{LayoutEffect, diff_fields};
use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;
use super::super::transitions::{
    FrameTransition, OnScreenTransitionPolicy, TransitionBegin, TransitionPolicy,
};
use super::apply::{apply_interactive_preview, apply_interactive_preview_with_transitions};
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutPresentation, PassFacts, Rect, StandInPresenter,
    WindowId, WindowWriting,
};
use std::collections::{BTreeSet, HashMap};

/// Apply tree geometry using only the previous layout effect projection. This
/// path is for continuous pointer interaction: it must not read live window
/// frames or constraints, and it never waits for AX readback.
pub fn apply_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> LayoutPassReport {
    let policy = OnScreenTransitionPolicy::new();
    apply_interactive_layout_with_policy(
        tree,
        screen_bounds,
        writer,
        diagnostics,
        standins,
        memory,
        &policy,
    )
}

/// One leaf window's outcome from the shared interactive geometry pass.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreviewEntry {
    pub window_id: WindowId,
    /// The effect an interactive landing would apply for this window, derived
    /// from the same cached facts the landing uses.
    pub effect: LayoutEffect,
    /// The transition an interactive landing would report for this window.
    pub transition: FrameTransition,
    /// Whether an interactive landing would write this window: its remembered
    /// effect differs from the preview effect.
    pub changed: bool,
    /// Whether the window had a remembered effect before this pass. The
    /// landing reports `TargetChanged` for a changed window with a previous
    /// effect and `InitialTarget` for one without.
    pub had_previous: bool,
}

/// The geometry part of an interactive pass, split from its write part: same
/// tree, same cached `LayoutMemory` constraints, same three-state evaluation
/// as [`apply_interactive_layout_with_policy`]. The traversal never writes a
/// window, never reads live window frames or constraints, never waits for AX
/// readback, and never touches memory (ADR-0014 §4 applies unchanged to the
/// preview path; ADR-0040 shares this pass between landing and drag preview).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractivePreview {
    pub layouts: HashMap<crate::NodeId, Rect>,
    pub entries: Vec<InteractivePreviewEntry>,
}

/// Compute what one interactive pass would do, without doing any of it. The
/// write target stays with the caller: the landing applies the changed
/// entries through `WindowWriting`, the drag preview feeds them to the
/// stand-in presenter instead.
pub fn preview_interactive_layout(
    tree: &ContainerTree,
    screen_bounds: Rect,
    memory: &LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> InteractivePreview {
    let layouts = tree.compute_layout(screen_bounds);
    let mut entries = Vec::new();
    for (node_id, window_id) in tree.all_leaves() {
        let Some(container_rect) = layouts.get(&node_id).copied() else {
            continue;
        };
        let previous = memory.last_applied.get(&window_id).copied();
        let effect = if let Some(facts) = memory.window_facts(window_id) {
            let state = evaluate_window_state_with_frame(
                facts.limits,
                facts.live_frame,
                container_rect,
                screen_bounds,
                &tree.config,
            );
            LayoutEffect::from_state(&state)
        } else {
            match previous {
                Some(LayoutEffect::PlaceRealWindow(_)) | None => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::ParkedRealWindow { .. }) => {
                    LayoutEffect::PlaceRealWindow(container_rect)
                }
                Some(LayoutEffect::SnapshotProxy {
                    offscreen_rect,
                    best_capture_size,
                    ..
                }) => LayoutEffect::SnapshotProxy {
                    proxy_rect: container_rect,
                    offscreen_rect,
                    target_aspect_ratio: if container_rect.size.height > 0.0 {
                        container_rect.size.width / container_rect.size.height
                    } else {
                        1.0
                    },
                    best_capture_size,
                },
            }
        };
        let (transition, changed, had_previous) = diff_fields(
            previous.map(LayoutEffect::frame),
            effect,
            previous,
            transition_policy,
        );
        entries.push(InteractivePreviewEntry {
            window_id,
            effect,
            transition,
            changed,
            had_previous,
        });
    }
    InteractivePreview { layouts, entries }
}

pub fn apply_interactive_layout_with_policy(
    tree: &ContainerTree,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    transition_policy: &dyn TransitionPolicy,
) -> LayoutPassReport {
    let preview = preview_interactive_layout(tree, screen_bounds, memory, transition_policy);
    apply_interactive_preview(preview, writer, diagnostics, standins, memory)
}

/// The interactive pass with the presentation strategy (ADR-0042, ticket 04):
/// the command-entry landing whose changed windows may begin transition
/// timelines — the Slot Drag MouseUp swap's path. `write_through` names the
/// windows whose presentation the pointer gesture already owns (its follow
/// covers), which are written through the caller's writer — a `ParkedLandingWriter`
/// when the gesture parked them — and never begin a second animation.
// The pass signature plus the strategy and the follow-write set; the settled
// pass carries the same list plus one parameter (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn apply_interactive_layout_with_presentation(
    tree: &ContainerTree,
    facts: PassFacts,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    presentation: &mut dyn LayoutPresentation,
    transition_policy: &dyn TransitionPolicy,
    write_through: &BTreeSet<WindowId>,
) -> (LayoutPassReport, Vec<TransitionBegin>) {
    let preview = preview_interactive_layout(tree, facts.screen_bounds, memory, transition_policy);
    apply_interactive_preview_with_transitions(
        preview,
        writer,
        diagnostics,
        standins,
        memory,
        presentation,
        facts,
        write_through,
    )
}
