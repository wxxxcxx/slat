use super::state::EngineState;
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutConfig, LayoutMemory, LayoutPassReport, Rect,
    SpaceId, StandInPresenter, WindowId, WindowReading, WindowWriting,
};
use std::collections::BTreeMap;

impl EngineState {
    /// World-import seam: drops the recorded layout facts of every Known Space.
    ///
    /// No runtime path may call this. Only `#[cfg(test)]` fixtures clear every
    /// Space at once; production drops one Space's facts through
    /// [`crate::KnownSpaces::clear_current_layout_memory`] and the global tiling switch
    /// through the engine command path. `scripts/check-workspace` fails on any
    /// other caller.
    pub fn clear_layout_memory(&mut self) {
        self.spaces.clear_all_layout_memory();
    }

    /// Re-arm every Known Space's stalled-write episodes. Manual Reconcile
    /// calls this so an application-clamped window is rewritten once more on
    /// explicit user request instead of waiting for its target to change.
    pub fn rearm_clamped_layout_windows(&mut self) {
        self.spaces.rearm_clamped_layout_windows();
    }

    /// Layout configuration is engine-level: every Known Space observes the new
    /// configuration, and later Known Spaces inherit it.
    pub fn update_layout_config(&mut self, update: impl FnOnce(&mut LayoutConfig)) {
        let mut config = self.spaces.config().clone();
        update(&mut config);
        self.spaces.set_config(config);
    }

    pub fn floating_move_step(&self) -> f64 {
        self.spaces.config().floating_move_step
    }

    /// The layout pass's per-Space state: the current (or named) Known
    /// Space's Spine Tree and Layout Memory. The daemon owns the pass wiring
    /// — origin, writer wrapping, presentation — and calls the layout pass
    /// entry points directly with these; this is a state projection, not a
    /// pass of its own.
    pub fn layout_pass_state(
        &mut self,
        space: Option<SpaceId>,
    ) -> Option<(ContainerTree, &mut LayoutMemory)> {
        self.spaces.layout_pass_state(space)
    }

    /// Land one finished transition timeline (ADR-0041, ticket 02).
    // Mirrors the domain landing's parameter list; bundling into a struct
    // would only move the same eight facts around (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        self.spaces.land_transition_window(
            space,
            window_id,
            target,
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
        )
    }

    /// Land one finished transition whose window's Space is no longer visible
    /// (ticket 06): same two-leg landing through the off-Space locator.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        self.spaces.land_transition_window_off_space(
            space,
            window_id,
            target,
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
        )
    }

    /// Apply a resolved Maximize exit plan without reading live window facts.
    /// Callers build the placements from the Window Chain and Layout Memory so
    /// the exit lands in the same command even though Maximize's own writes
    /// invalidated the Accessibility snapshot.
    pub fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        placements: &[crate::MaximizeExitPlacement],
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_maximize_exit_placements(space, placements, writer, diagnostics, standins)
    }

    /// Run the Maximize pass over the current Known Space. The pass reads the
    /// Space's recorded Maximize state and live window facts, so this stays a
    /// real pass of the layout family rather than a wrapper.
    pub fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_maximize_layout(screen_bounds, desktop, writer, diagnostics, standins)
    }

    pub fn maximize_for_space(&self, space: SpaceId) -> Option<&crate::MaximizeState> {
        self.spaces.maximize_for_space(space)
    }

    pub fn maximize_target(&self) -> Option<WindowId> {
        self.spaces.maximize_target()
    }

    pub fn is_maximizing(&self) -> bool {
        self.spaces.is_maximizing()
    }

    pub fn start_maximize(
        &mut self,
        target: WindowId,
        target_return_frame: Rect,
        parked_return_frames: BTreeMap<WindowId, Rect>,
    ) -> Option<crate::MaximizeState> {
        self.spaces
            .start_maximize(target, target_return_frame, parked_return_frames)
    }

    pub fn stop_maximize(&mut self) -> Option<crate::MaximizeExit> {
        self.spaces.stop_maximize()
    }

    pub fn stop_maximize_in_space(&mut self, space: SpaceId) -> Option<crate::MaximizeExit> {
        self.spaces.stop_maximize_in_space(space)
    }

    pub fn maximizing_spaces(&self) -> Vec<SpaceId> {
        self.spaces.maximizing_spaces()
    }
}
