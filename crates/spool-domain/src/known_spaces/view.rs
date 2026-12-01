use super::state::KnownSpaceState;
use super::types::MaximizeState;
use crate::{
    ContainerTree, FloatingLayer, FocusOwner, LayoutConfig, LayoutMemory, SlotProfile, WindowChain,
    WindowId,
};
use std::collections::BTreeSet;

/// Read-only view of one Known Space. `tree()` is always a newly built Spine
/// Tree projection; callers cannot mutate it to change layout truth.
#[derive(Debug, Clone, Copy)]
pub struct KnownSpaceView<'a> {
    state: &'a KnownSpaceState,
    config: &'a LayoutConfig,
}

impl<'a> KnownSpaceView<'a> {
    pub(in crate::known_spaces) fn new(
        state: &'a KnownSpaceState,
        config: &'a LayoutConfig,
    ) -> Self {
        Self { state, config }
    }

    pub fn spine_tree(&self) -> ContainerTree {
        self.state.spine_tree(self.config)
    }

    pub fn window_chain(&self) -> &'a WindowChain {
        &self.state.window_chain
    }

    pub fn slot_profile(&self) -> &'a SlotProfile {
        &self.state.slot_profile
    }

    pub fn floating_layer(&self) -> &'a FloatingLayer {
        &self.state.floating_layer
    }

    pub fn focus_owner(&self) -> FocusOwner {
        self.state.focus_owner
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        match self.state.focus_owner {
            FocusOwner::Tiling(window_id) | FocusOwner::Floating(window_id) => Some(window_id),
            FocusOwner::None => None,
        }
    }

    pub fn layout_memory(&self) -> &'a LayoutMemory {
        &self.state.layout_memory
    }

    pub fn maximize(&self) -> Option<&'a MaximizeState> {
        self.state.maximize.as_ref()
    }

    pub fn maximize_target(&self) -> Option<WindowId> {
        self.state.maximize.as_ref().map(|state| state.target)
    }

    pub fn is_maximizing(&self) -> bool {
        self.state.maximize.is_some()
    }

    pub fn user_floating(&self) -> &'a BTreeSet<WindowId> {
        &self.state.user_floating
    }

    pub fn window_ids(&self) -> Vec<WindowId> {
        self.state.window_ids()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.state.contains_window(window_id)
    }
}
