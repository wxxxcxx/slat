//! Presentation-facing extensions over the core Known Spaces state machine.

use crate::legacy::layout::LayoutMemoryExt;

use crate::legacy::{
    DiagnosticsReporting, LayoutEffect, LayoutPassReport, LiveWindow, LogicalWindowId,
    MaximizeExitPlacement, MaximizeLayoutContext, PlannedWindowWrite, Rect, Size, SpaceId,
    StandInPresenter, WindowLimits, WindowReading, WindowWriting, ids::legacy_surface_to_logical,
};
use slat_core::{KnownSpaces, ReconcileWindow, ReconcileWindowFacts, WindowClassificationFacts};

/// Concrete Known Spaces state the platform API drives.
pub type ConcreteKnownSpaces = KnownSpaces<LayoutEffect, WindowLimits>;

impl ReconcileWindow for LiveWindow {
    fn reconcile_facts(&self) -> ReconcileWindowFacts {
        ReconcileWindowFacts {
            window_id: legacy_surface_to_logical(self.id()),
            classification: WindowClassificationFacts::from(self),
            is_resizable: self.is_resizable,
            is_tiling_eligible: self.is_tiling_eligible(),
            has_accessibility_facts: self.has_accessibility_facts(),
        }
    }
}

/// Layout-bridge and presentation-dependent operations over [`KnownSpaces`].
pub trait KnownSpacesExt {
    fn parked_window_ids(&self) -> Vec<LogicalWindowId>;
    fn parks_real_window(&self, window_id: LogicalWindowId) -> bool;
    fn parked_frames(&self) -> Vec<(LogicalWindowId, Rect, SpaceId)>;
    fn reanchor_parked_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool;

    /// Land one finished transition timeline in the named Known Space. The
    /// window's remembered effect records the target only when the single
    /// `Unpark` write lands; a refusal leaves the cover up for reconcile to
    /// converge.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool;

    /// [`Self::land_transition_window`] for a window whose Space is no longer
    /// visible (ticket 06): the same single-`Unpark` landing through an
    /// off-Space-capable writer.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool;

    /// Applies a Maximize exit plan to a named Known Space. The plan is already
    /// resolved from the Window Chain and recorded constraints, so this reads no
    /// live window facts and never waits for an Accessibility generation.
    #[allow(clippy::too_many_arguments)]
    fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        target: LogicalWindowId,
        placements: &[MaximizeExitPlacement],
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport;

    fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport;

    /// [`Self::apply_maximize_layout`] addressed to a named Known Space.
    /// Monocle evaluates the Space the user is looking at, which is not always
    /// the engine's current one.
    fn apply_maximize_layout_in_space(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport;

    /// Record that a gesture-owned settlement left `window_id` as a resident
    /// Snapshot Proxy at `proxy_rect` (Split Handle drag release). The next
    /// reconcile judges the proxy against this new rect, not the pre-drag one.
    fn record_standin_proxy(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    ) -> bool;

    /// The one write a settled layout pass would owe `window_id` in `space`.
    ///
    /// `limits` and `live_frame` come from a direct read of that window, so
    /// this answers while the whole-session snapshot generation is still
    /// invalidated. The target is the same `compute_layout` /
    /// `evaluate_layout_effect` decision a reconcile makes; the
    /// "already in place" test is the same tolerance rule, which is what makes
    /// the following settled pass skip the write instead of repeating it.
    fn planned_window_write(
        &self,
        space: SpaceId,
        window_id: LogicalWindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
        screen_bounds: Rect,
    ) -> Option<PlannedWindowWrite>;
}

impl KnownSpacesExt for ConcreteKnownSpaces {
    fn parked_window_ids(&self) -> Vec<LogicalWindowId> {
        self.hidden_window_ids()
    }

    fn parks_real_window(&self, window_id: LogicalWindowId) -> bool {
        self.hides_real_window(window_id)
    }

    fn parked_frames(&self) -> Vec<(LogicalWindowId, Rect, SpaceId)> {
        self.hidden_frames()
    }

    fn reanchor_parked_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool {
        self.reanchor_hidden_window(window_id, frame)
    }

    #[allow(clippy::too_many_arguments)]
    fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool {
        let fade_out_ms = self.config().standin_fade_out_duration_ms;
        let Some(memory) = self.layout_memory_mut_for_space(Some(space)) else {
            return false;
        };
        crate::legacy::land_transition_window(
            window_id,
            LayoutEffect::PlaceRealWindow(target),
            writer,
            diagnostics,
            standins,
            memory,
            fade_out_ms,
            reader,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool {
        let Some(memory) = self.layout_memory_mut_for_space(Some(space)) else {
            return false;
        };
        crate::legacy::land_transition_window_off_space(
            window_id,
            LayoutEffect::PlaceRealWindow(target),
            writer,
            diagnostics,
            standins,
            memory,
            reader,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        target: LogicalWindowId,
        placements: &[MaximizeExitPlacement],
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let config = self.config().clone();
        let Some(memory) = self.layout_memory_mut_for_space(Some(space)) else {
            return LayoutPassReport::default();
        };
        crate::legacy::apply_maximize_exit_placements(
            target,
            placements,
            screen_bounds,
            &config,
            writer,
            diagnostics,
            standins,
            memory,
        )
    }

    fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        apply_maximize_layout_for(
            self,
            None,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
        )
    }

    fn apply_maximize_layout_in_space(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        apply_maximize_layout_for(
            self,
            Some(space),
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
        )
    }

    fn record_standin_proxy(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    ) -> bool {
        let Some(memory) = self.layout_memory_mut_for_space(Some(space)) else {
            return false;
        };
        memory.record_resident_proxy(
            window_id,
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio,
            best_capture_size,
        );
        true
    }

    fn planned_window_write(
        &self,
        space: SpaceId,
        window_id: LogicalWindowId,
        limits: WindowLimits,
        live_frame: Option<Rect>,
        screen_bounds: Rect,
    ) -> Option<PlannedWindowWrite> {
        let tree = self.tree_for_space(space)?;
        let (node_id, _) = tree.find_leaf(window_id)?;
        let container_rect = *tree.compute_layout(screen_bounds).get(&node_id)?;
        crate::legacy::planned_window_write(
            limits,
            live_frame,
            container_rect,
            screen_bounds,
            self.config(),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_maximize_layout_for(
    spaces: &mut ConcreteKnownSpaces,
    space: Option<SpaceId>,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
) -> LayoutPassReport {
    let config = spaces.config().clone();
    let Some(space) = space.or(spaces.current_space()) else {
        return LayoutPassReport::default();
    };
    let Some(maximize) = spaces.maximize_for_space(space).cloned() else {
        return LayoutPassReport::default();
    };
    let window_ids = spaces.window_ids_for_space(space);
    let mut hidden_return_frames = maximize.hidden_return_frames.clone();
    let Some(memory) = spaces.layout_memory_mut_for_space(Some(space)) else {
        return LayoutPassReport::default();
    };
    let report = crate::legacy::apply_maximize_layout(
        MaximizeLayoutContext {
            window_ids: &window_ids,
            target: maximize.target,
            target_was_proxy: maximize.target_return_state.is_some(),
            screen_bounds,
            config: &config,
            desktop,
            writer,
            diagnostics,
            parked_return_frames: &mut hidden_return_frames,
        },
        memory,
        standins,
    );
    if let Some(maximize) = spaces.maximize_for_space_mut(space) {
        maximize.hidden_return_frames = hidden_return_frames;
    }
    report
}
