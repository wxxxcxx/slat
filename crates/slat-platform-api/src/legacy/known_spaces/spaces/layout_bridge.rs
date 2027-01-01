use super::super::types::ActiveSpaceOutcome;
use super::KnownSpaces;
use crate::legacy::layout::{LayoutMemory, LayoutMemoryExt};
use crate::legacy::{
    ContainerTree, DiagnosticsReporting, LayoutPassReport, LogicalWindowId, Rect, SpaceId,
    StandInPresenter, WindowReading, WindowWriting,
};

impl KnownSpaces {
    /// The layout pass's per-Space state: the current (or named) Known
    /// Space's Spine Tree and Layout Memory, assembled for a layout pass.
    /// `None` means the Space has no state yet; callers decide what an
    /// absent Space means instead of running a pass over nothing.
    pub fn layout_pass_state(
        &mut self,
        space: Option<SpaceId>,
        focus: crate::legacy::FocusOwner,
    ) -> Option<(ContainerTree, &mut LayoutMemory)> {
        let config = self.config.clone();
        let state = match space {
            Some(space) => self.spaces.get_mut(&space)?,
            None => self.current_state_mut()?,
        };
        let tree = state.spine_tree_with_focus(&config, focus);
        Some((tree, &mut state.layout_memory))
    }

    /// Computes full-target slot rectangles through `slat_core::compute_slot_rects`
    /// alongside the Space's `LayoutMemory` for the live settled layout pass.
    pub fn layout_pass_targets(
        &mut self,
        space: Option<SpaceId>,
        screen_bounds: Rect,
    ) -> Option<(
        Vec<(LogicalWindowId, Rect)>,
        slat_core::LayoutConfig,
        &mut LayoutMemory,
    )> {
        let config = self.config.clone();
        let params = slat_core::CoreLayoutParams {
            space_padding: config.space_padding,
            container_padding: config.container_padding,
            ratio_presets: config.ratio_presets.clone(),
            ratio_step: config.ratio_step,
            focus_wrapping: config.focus_wrapping,
            warp_pointer_on_focus: false,
        };
        let state = match space {
            Some(space) => self.spaces.get_mut(&space)?,
            None => self.current_state_mut()?,
        };
        let targets = slat_core::compute_slot_rects(
            &state.window_chain,
            &state.slot_profile,
            screen_bounds,
            &params,
        );
        Some((targets, config, &mut state.layout_memory))
    }

    /// The current Known Space's Layout Memory alone, for engine-loop work
    /// that judges memory state without running a layout pass (the tween
    /// settle scan, ADR-0044 Amendment 6). Unlike [`Self::layout_pass_state`]
    /// it builds no Spine Tree, so the 60 Hz loop may call it every tick.
    pub fn current_layout_memory_mut(&mut self) -> Option<&mut LayoutMemory> {
        Some(&mut self.current_state_mut()?.layout_memory)
    }

    /// Land one finished transition timeline in the named Known Space. The
    /// window's remembered effect records the target only when the single
    /// `Unpark` write lands; a refusal leaves the cover up for reconcile to
    /// converge.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    pub fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool {
        let fade_out_ms = self.config.standin_fade_out_duration_ms;
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::legacy::land_transition_window(
            window_id,
            crate::legacy::LayoutEffect::PlaceRealWindow(target),
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
            fade_out_ms,
            reader,
        )
    }

    /// [`Self::land_transition_window`] for a window whose Space is no longer
    /// visible (ticket 06): the same single-`Unpark` landing through an
    /// off-Space-capable writer.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    pub fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        reader: Option<&dyn WindowReading>,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::legacy::land_transition_window_off_space(
            window_id,
            crate::legacy::LayoutEffect::PlaceRealWindow(target),
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
            reader,
        )
    }

    /// Applies a Maximize exit plan to a named Known Space. The plan is already
    /// resolved from the Window Chain and recorded constraints, so this reads no
    /// live window facts and never waits for an Accessibility generation.
    pub fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        target: LogicalWindowId,
        placements: &[crate::legacy::MaximizeExitPlacement],
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let config = self.config.clone();
        let Some(state) = self.spaces.get_mut(&space) else {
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
            &mut state.layout_memory,
        )
    }

    pub fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.apply_maximize_layout_for(None, screen_bounds, desktop, writer, diagnostics, standins)
    }

    /// [`Self::apply_maximize_layout`] addressed to a named Known Space. Monocle
    /// evaluates the Space the user is looking at, which is not always the
    /// engine's current one.
    pub fn apply_maximize_layout_in_space(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.apply_maximize_layout_for(
            Some(space),
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
        )
    }

    fn apply_maximize_layout_for(
        &mut self,
        space: Option<SpaceId>,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let config = self.config.clone();
        let Some(state) = (match space {
            Some(space) => self.spaces.get_mut(&space),
            None => self.current_state_mut(),
        }) else {
            return LayoutPassReport::default();
        };
        let Some(maximize) = state.maximize.clone() else {
            return LayoutPassReport::default();
        };
        let window_ids = state.window_ids();
        let mut parked_return_frames = maximize.parked_return_frames.clone();
        let report = crate::legacy::apply_maximize_layout(
            crate::legacy::MaximizeLayoutContext {
                window_ids: &window_ids,
                target: maximize.target,
                target_was_proxy: maximize.target_was_proxy,
                screen_bounds,
                config: &config,
                desktop,
                writer,
                diagnostics,
                parked_return_frames: &mut parked_return_frames,
            },
            &mut state.layout_memory,
            standins,
        );
        if let Some(maximize) = &mut state.maximize {
            maximize.parked_return_frames = parked_return_frames;
        }
        report
    }

    /// Record that a gesture-owned settlement left `window_id` as a resident
    /// Snapshot Proxy at `proxy_rect` (Split Handle drag release). The next
    /// reconcile judges the proxy against this new rect, not the pre-drag one.
    pub fn record_standin_proxy(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: crate::legacy::Size,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.layout_memory.record_resident_proxy(
            window_id,
            proxy_rect,
            offscreen_rect,
            target_aspect_ratio,
            best_capture_size,
        );
        true
    }

    pub fn clear_current_layout_memory(&mut self) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.layout_memory.clear();
        ActiveSpaceOutcome::Applied
    }

    pub fn clear_all_layout_memory(&mut self) {
        for state in self.spaces.values_mut() {
            state.layout_memory.clear();
        }
    }

    /// Drop the stalled-write episodes of every Known Space so the next pass
    /// reads their live frames again. Manual Reconcile owns this: the bounded
    /// retry stops rewriting a clamped window until its target changes, and an
    /// explicit user request is the escape hatch (ADR-0006 revision 8).
    pub fn rearm_clamped_layout_windows(&mut self) {
        for state in self.spaces.values_mut() {
            state.layout_memory.rearm_clamped_windows();
        }
    }
}
