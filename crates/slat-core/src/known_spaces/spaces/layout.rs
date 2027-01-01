use super::super::types::ActiveSpaceOutcome;
use super::KnownSpaces;
use crate::{
    ContainerTree, CoreLayoutParams, FocusOwner, LayoutConfig, LayoutMemory, LayoutRecord,
    LogicalWindowId, Rect, SpaceId, compute_slot_rects,
};

impl<E: LayoutRecord, F> KnownSpaces<E, F> {
    /// The layout pass's per-Space state: the current (or named) Known
    /// Space's Spine Tree and Layout Memory, assembled for a layout pass.
    /// `None` means the Space has no state yet; callers decide what an
    /// absent Space means instead of running a pass over nothing.
    pub fn layout_pass_state(
        &mut self,
        space: Option<SpaceId>,
        focus: FocusOwner,
    ) -> Option<(ContainerTree, &mut LayoutMemory<E, F>)> {
        let config = self.config.clone();
        let state = match space {
            Some(space) => self.spaces.get_mut(&space)?,
            None => self.current_state_mut()?,
        };
        let tree = state.spine_tree_with_focus(&config, focus);
        Some((tree, &mut state.layout_memory))
    }

    /// Computes full-target slot rectangles through [`crate::compute_slot_rects`]
    /// alongside the Space's `LayoutMemory` for the live settled layout pass.
    pub fn layout_pass_targets(
        &mut self,
        space: Option<SpaceId>,
        screen_bounds: Rect,
    ) -> Option<(
        Vec<(LogicalWindowId, Rect)>,
        LayoutConfig,
        &mut LayoutMemory<E, F>,
    )> {
        let config = self.config.clone();
        let params = CoreLayoutParams {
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
        let targets = compute_slot_rects(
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
    pub fn current_layout_memory_mut(&mut self) -> Option<&mut LayoutMemory<E, F>> {
        Some(&mut self.current_state_mut()?.layout_memory)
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
