use super::super::types::ActiveSpaceOutcome;
use super::KnownSpaces;
use crate::{
    ContainerTree, DiagnosticsReporting, LayoutMemory, LayoutPassReport, LogicalWindowId, Rect,
    SpaceId, StandInPresenter, WindowReading, WindowWriting,
};

/// One Monocle target handoff, addressed to the Known Space it happens in.
///
/// The caller resolves both container frames from engine truth (the same
/// Spine Tree layout the ordinary pass uses), so the domain never re-derives
/// geometry from live window facts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonocleHandoff {
    pub space: SpaceId,
    pub previous_target: LogicalWindowId,
    pub previous_return_frame: Rect,
    pub target: LogicalWindowId,
    pub target_return_frame: Rect,
    /// The target's live frame when the handoff was decided, used to verify
    /// it is really parked offscreen. `None` when the read failed.
    pub target_live_frame: Option<Rect>,
    pub screen_bounds: Rect,
}

impl KnownSpaces {
    /// The layout pass's per-Space state: the current (or named) Known
    /// Space's Spine Tree and Layout Memory, assembled for a layout pass.
    /// `None` means the Space has no state yet; callers decide what an
    /// absent Space means instead of running a pass over nothing.
    pub fn layout_pass_state(
        &mut self,
        space: Option<SpaceId>,
        focus: crate::FocusOwner,
    ) -> Option<(ContainerTree, &mut LayoutMemory)> {
        let config = self.config.clone();
        let state = match space {
            Some(space) => self.spaces.get_mut(&space)?,
            None => self.current_state_mut()?,
        };
        let tree = state.spine_tree_with_focus(&config, focus);
        Some((tree, &mut state.layout_memory))
    }

    /// The current Known Space's Layout Memory alone, for engine-loop work
    /// that judges memory state without running a layout pass (the tween
    /// settle scan, ADR-0044 Amendment 6). Unlike [`Self::layout_pass_state`]
    /// it builds no Spine Tree, so the 60 Hz loop may call it every tick.
    pub fn current_layout_memory_mut(&mut self) -> Option<&mut LayoutMemory> {
        Some(&mut self.current_state_mut()?.layout_memory)
    }

    /// Land one finished transition timeline in the named Known Space. The
    /// window's remembered effect records the target only when the two-leg
    /// write lands; a refusal leaves the cover up for reconcile to converge.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::land_transition_window(
            window_id,
            crate::LayoutEffect::PlaceRealWindow(target),
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    /// [`Self::land_transition_window`] for a window whose Space is no longer
    /// visible (ticket 06): the same landing through the off-Space locator.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: LogicalWindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        crate::land_transition_window_off_space(
            window_id,
            crate::LayoutEffect::PlaceRealWindow(target),
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    /// Applies a Maximize exit plan to a named Known Space. The plan is already
    /// resolved from the Window Chain and recorded constraints, so this reads no
    /// live window facts and never waits for an Accessibility generation.
    pub fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        target: LogicalWindowId,
        placements: &[crate::MaximizeExitPlacement],
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let config = self.config.clone();
        let Some(state) = self.spaces.get_mut(&space) else {
            return LayoutPassReport::default();
        };
        crate::apply_maximize_exit_placements(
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

    /// Hand the maximize frame from one tiling window to another inside
    /// `space` (Monocle's direct handoff, ADR-0023 Amendment §3): retarget the
    /// Space's transient Maximize record and write exactly the two windows.
    ///
    /// The caller resolves both container frames from engine truth before
    /// calling; `None` means the Space holds no Maximize to hand over, so
    /// nothing was written.
    pub fn apply_monocle_handoff(
        &mut self,
        handoff: &MonocleHandoff,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> Option<LayoutPassReport> {
        let config = self.config.clone();
        let departed = (handoff.previous_target, handoff.previous_return_frame);
        let state = self.spaces.get_mut(&handoff.space)?.retarget_maximize(
            handoff.target,
            handoff.target_return_frame,
            Some(departed),
        )?;
        // The handoff's writes belong to this Space's Layout Memory, the same
        // record the entry and the exit record into.
        let memory = &mut self.spaces.get_mut(&handoff.space)?.layout_memory;
        let report = crate::apply_maximize_handoff(
            crate::MaximizeHandoffContext {
                previous_target: handoff.previous_target,
                previous_return_frame: handoff.previous_return_frame,
                target: state.target,
                target_return_frame: handoff.target_return_frame,
                target_live_frame: handoff.target_live_frame,
                screen_bounds: handoff.screen_bounds,
                config: &config,
                writer,
                diagnostics,
            },
            memory,
            standins,
        );
        Some(report)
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
        let report = crate::apply_maximize_layout(
            crate::MaximizeLayoutContext {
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
        best_capture_size: crate::Size,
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
