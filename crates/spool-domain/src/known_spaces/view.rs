use super::state::KnownSpaceState;
use super::types::MaximizeState;
use crate::{
    ContainerTree, FloatingLayer, FocusOwner, LayoutConfig, LayoutMemory, LogicalWindowId,
    SlotProfile, WindowChain,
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

    /// The Spine Tree with this pass's Focus Owner carried as the Focused
    /// Container input.
    pub fn spine_tree_with_focus(&self, focus: FocusOwner) -> ContainerTree {
        self.state.spine_tree_with_focus(self.config, focus)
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

    /// The Focus Owner resolved from the last `FocusChanged` event.
    ///
    /// `focus_event` is the daemon's focus event trace, the only durable
    /// focus fact in the system. A `None`, or a window this Space does not
    /// manage, resolves to this Space's entry point.
    pub fn focus_owner(&self, focus_event: Option<LogicalWindowId>) -> FocusOwner {
        self.state.focus_owner_for(focus_event)
    }

    pub fn focused_window_id(
        &self,
        focus_event: Option<LogicalWindowId>,
    ) -> Option<LogicalWindowId> {
        match self.focus_owner(focus_event) {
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

    pub fn maximize_target(&self) -> Option<LogicalWindowId> {
        self.state.maximize.as_ref().map(|state| state.target)
    }

    pub fn is_maximizing(&self) -> bool {
        self.state.maximize.is_some()
    }

    /// Whether this Space is in Monocle (the Maximize press's display mode).
    pub fn is_monocle(&self) -> bool {
        self.state.is_monocle()
    }

    pub fn user_floating(&self) -> &'a BTreeSet<LogicalWindowId> {
        &self.state.user_floating
    }

    pub fn window_ids(&self) -> Vec<LogicalWindowId> {
        self.state.window_ids()
    }

    pub fn contains_window(&self, window_id: LogicalWindowId) -> bool {
        self.state.contains_window(window_id)
    }
}
