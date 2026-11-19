//! Shared engine command entry for daemon and future migrated commands.

use crate::{
    ContainerId, ContainerNode, ContainerSpaceMoveOutcome, ContainerTree, DiagnosticsReporting,
    FloatingLayer, FocusCommand, FocusDirection, FocusOwner, KnownSpaceSwitchOutcome,
    KnownSpaceView, KnownSpaces, LayoutConfig, LayoutMemory, LayoutPassReport, LiveWindow, NodeId,
    Rect, Size, SpaceId, SplitOrientation, StandInPresenter, WindowClass, WindowId, WindowReading,
    WindowWriting,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCommand {
    Toggle,
    ToggleFloating,
    Layout(SplitOrientation),
    Focus {
        command: FocusCommand,
        floating_entry: Option<WindowId>,
    },
    Swap(FocusDirection),
    SwapWindow(FocusDirection),
    SwapContainers {
        container_a: crate::ContainerId,
        container_b: crate::ContainerId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutCommandStatus {
    Changed,
    Unchanged,
}

impl LayoutCommandStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::Unchanged => "unchanged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSwapRejection {
    Busy,
    NoFocusedContainer,
    NoNeighbour,
    SameContainer,
    NotFound,
    OverlappingSubtrees,
    CrossTree,
    UnsupportedContainer,
}

impl ContainerSwapRejection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::NoFocusedContainer => "noFocusedContainer",
            Self::NoNeighbour => "noNeighbour",
            Self::SameContainer => "sameContainer",
            Self::NotFound => "notFound",
            Self::OverlappingSubtrees => "overlappingSubtrees",
            Self::CrossTree => "unsupportedCrossTree",
            Self::UnsupportedContainer => "unsupportedContainer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSwapOutcome {
    Swapped {
        container_a: crate::NodeId,
        container_b: crate::NodeId,
    },
    Rejected(ContainerSwapRejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCommandResult {
    Toggled {
        tiling_enabled: bool,
    },
    ToggledFloating {
        layer: Option<WindowClass>,
    },
    Layout {
        status: LayoutCommandStatus,
        orientation: SplitOrientation,
    },
    Focused {
        command: FocusCommand,
        owner: FocusOwner,
        focused_window: Option<WindowId>,
        changed: bool,
    },
    Swapped {
        outcome: ContainerSwapOutcome,
    },
}

/// Empty read-only projections that answer reads while no Known Space is active.
///
/// They exist only so legacy callers that always had a Tree, Floating Layer and
/// Layout Memory keep working; nothing is ever written to them.
#[derive(Debug, Clone, PartialEq)]
struct NoSpaceProjection {
    tree: ContainerTree,
    floating_layer: FloatingLayer,
    layout_memory: LayoutMemory,
}

impl NoSpaceProjection {
    fn new(config: LayoutConfig) -> Self {
        Self {
            tree: ContainerTree::new(config),
            floating_layer: FloatingLayer::new(),
            layout_memory: LayoutMemory::default(),
        }
    }
}

/// Compatibility adapter over [`KnownSpaces`].
///
/// Per-Space Tree, Floating Layer, Focus Owner, `user_floating` and Layout
/// Memory live in [`KnownSpaces`] and nowhere else. This type adds only the
/// engine-level tiling switch, the screen bounds used by commands that carry no
/// geometry, and empty projections for reads that happen before any Known Space
/// is active.
///
/// It is not a command entry: [`EngineState::execute`] runs commands against
/// [`KnownSpaces`] directly. The adapter stays for callers that still read and
/// write single-Space state through it.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowModel {
    spaces: KnownSpaces,
    tiling_enabled: bool,
    screen_bounds: Rect,
    no_space: NoSpaceProjection,
}

impl WindowModel {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            no_space: NoSpaceProjection::new(config.clone()),
            spaces: KnownSpaces::new(config),
            tiling_enabled: true,
            screen_bounds: Rect::default(),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    /// The current Known Space's Tree, or an empty Tree while none is active.
    pub fn tree(&self) -> &ContainerTree {
        self.spaces
            .current_view()
            .map(|view| view.tree())
            .unwrap_or(&self.no_space.tree)
    }

    pub fn layout_memory(&self) -> &LayoutMemory {
        self.spaces
            .current_view()
            .map(|view| view.layout_memory())
            .unwrap_or(&self.no_space.layout_memory)
    }

    pub fn floating_layer(&self) -> &FloatingLayer {
        self.spaces
            .current_view()
            .map(|view| view.floating_layer())
            .unwrap_or(&self.no_space.floating_layer)
    }

    /// Layout configuration is engine-level: later Known Spaces inherit it.
    pub fn update_layout_config(&mut self, update: impl FnOnce(&mut LayoutConfig)) {
        let mut config = self.spaces.config().clone();
        update(&mut config);
        self.no_space.tree.config = config.clone();
        self.spaces.set_config(config);
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.screen_bounds = screen_bounds;
        self.spaces.retile(window_ids, screen_bounds);
    }

    pub fn insert_dwindle(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.screen_bounds = screen_bounds;
        self.spaces.insert_dwindle(window_ids, screen_bounds);
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) {
        self.spaces.add_floating_window(window_id);
    }

    pub fn reconcile_live_window(&mut self, live: &LiveWindow, screen_bounds: Rect) -> WindowClass {
        self.screen_bounds = screen_bounds;
        self.spaces
            .reconcile_live_window(live, screen_bounds)
            .unwrap_or(WindowClass::Ignored)
    }

    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        self.spaces.touch_floating_recency(window_id);
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        self.spaces.focus_floating_window(window_id)
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.spaces.focused_window_id()
    }

    pub fn focus_owner(&self) -> FocusOwner {
        self.spaces.focus_owner()
    }

    pub fn remove_window(&mut self, window_id: WindowId) {
        self.spaces.remove_window(window_id);
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.spaces.current_space()
    }

    pub fn ensure_space(&mut self, space: SpaceId) {
        self.spaces.ensure_space(space);
    }

    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        self.spaces.switch_space(space)
    }

    pub fn initialized_spaces(&self) -> Vec<SpaceId> {
        self.spaces.known_spaces()
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree> {
        self.spaces.tree_for_space(space)
    }

    pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer> {
        self.spaces.floating_layer_for_space(space)
    }

    pub fn layout_memory_for_space(&self, space: SpaceId) -> Option<&LayoutMemory> {
        self.spaces.layout_memory_for_space(space)
    }

    /// Parked windows of every Known Space, not only the current one.
    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        self.spaces.parked_window_ids()
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.spaces.parks_real_window(window_id)
    }

    pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner {
        self.spaces.focus_owner_for_space(space)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId> {
        self.spaces.window_ids_for_space(space)
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool {
        self.spaces.contains_window_in_space(space, window_id)
    }

    pub fn is_floating_container(&self, window_id: WindowId) -> bool {
        self.spaces.is_floating_container(window_id)
    }

    pub fn insert_floating_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
    ) -> bool {
        self.spaces.insert_floating_into_space(space, window_id)
    }

    pub fn forget_from_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) {
        self.spaces.forget_window_in_other_spaces(window_id, keep);
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) {
        self.spaces.remove_from_space(space, window_id);
    }

    pub fn insert_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        screen_bounds: Rect,
    ) -> bool {
        self.spaces
            .insert_into_space(space, window_id, screen_bounds)
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.spaces.container_window_ids(space, container_id)
    }

    pub fn container_space(&self, container_id: ContainerId) -> Option<SpaceId> {
        self.spaces.container_space(container_id)
    }

    pub fn window_space(&self, window_id: WindowId) -> Option<SpaceId> {
        self.spaces.window_space(window_id)
    }

    pub fn move_container_to_space(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container_id: ContainerId,
        target_bounds: Rect,
        follow: bool,
    ) -> ContainerSpaceMoveOutcome {
        self.spaces.move_container_to_space(
            source_space,
            target_space,
            container_id,
            target_bounds,
            follow,
        )
    }

    /// Membership across every Known Space's Tree and Floating Layer.
    pub fn all_managed_window_ids(&self) -> Vec<WindowId> {
        self.spaces.managed_window_ids()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.spaces.contains_window(window_id)
    }

    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) {
        self.spaces.set_tree_root(root);
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) {
        self.spaces.set_focused_node(node_id);
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) {
        self.spaces
            .adjust_ratio(split_id, child_index, delta, min_size, parent_rect);
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        self.spaces.swap_windows(first, second)
    }

    pub fn clear_layout_memory(&mut self) {
        self.spaces.clear_all_layout_memory();
    }

    pub fn apply_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_layout(screen_bounds, desktop, writer, diagnostics, standins)
    }

    pub fn apply_interactive_layout(
        &mut self,
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_interactive_layout(screen_bounds, writer, diagnostics, standins)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineState {
    model: WindowModel,
}

impl EngineState {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            model: WindowModel::new(config),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.model.tiling_enabled()
    }

    pub fn model(&self) -> &WindowModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut WindowModel {
        &mut self.model
    }

    /// Runs one user command.
    ///
    /// Every per-Space read and write below goes through a [`KnownSpaces`]
    /// behavior operation. The two facts the command path still takes from the
    /// compatibility adapter are engine-level ones: the global tiling switch and
    /// the screen bounds a command carries no geometry for.
    pub fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        let WindowModel {
            spaces,
            tiling_enabled,
            screen_bounds,
            ..
        } = &mut self.model;
        match command {
            EngineCommand::Toggle => {
                *tiling_enabled = !*tiling_enabled;
                if !*tiling_enabled {
                    spaces.clear_all_layout_memory();
                }
                EngineCommandResult::Toggled {
                    tiling_enabled: *tiling_enabled,
                }
            }
            EngineCommand::ToggleFloating => EngineCommandResult::ToggledFloating {
                layer: spaces.toggle_floating(*screen_bounds),
            },
            EngineCommand::Layout(orientation) => EngineCommandResult::Layout {
                status: if spaces.set_orientation(orientation) == Some(true) {
                    LayoutCommandStatus::Changed
                } else {
                    LayoutCommandStatus::Unchanged
                },
                orientation,
            },
            EngineCommand::Focus {
                command,
                floating_entry,
            } => {
                let changed = spaces
                    .focus_command(command, floating_entry)
                    .unwrap_or(false);
                EngineCommandResult::Focused {
                    command,
                    owner: spaces.focus_owner(),
                    focused_window: spaces.focused_window_id(),
                    changed,
                }
            }
            EngineCommand::Swap(direction) => EngineCommandResult::Swapped {
                outcome: spaces.swap_focused(direction),
            },
            EngineCommand::SwapWindow(direction) => EngineCommandResult::Swapped {
                outcome: spaces.swap_focused_window(direction),
            },
            EngineCommand::SwapContainers {
                container_a,
                container_b,
            } => EngineCommandResult::Swapped {
                outcome: spaces.swap_containers(container_a, container_b),
            },
        }
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.model.retile(window_ids, screen_bounds);
    }

    pub fn insert_dwindle(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.model.insert_dwindle(window_ids, screen_bounds);
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) {
        self.model.add_floating_window(window_id);
    }

    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        self.model.touch_floating_recency(window_id);
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        self.model.focus_floating_window(window_id)
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.model.focused_window_id()
    }

    pub fn remove_window(&mut self, window_id: WindowId) {
        self.model.remove_window(window_id);
    }

    pub fn reconcile_live_window(&mut self, live: &LiveWindow, screen_bounds: Rect) -> WindowClass {
        self.model.reconcile_live_window(live, screen_bounds)
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.model.current_space()
    }

    /// Read-only projection of the current Known Space: its Tree, Floating
    /// Layer, Focus Owner, `user_floating` set and Layout Memory.
    ///
    /// Pointer interaction, the focus bubble and the system probe read the Space
    /// they act on here. `None` means no Known Space is active, so there is no
    /// Tree to hit-test and no Layout Memory to resolve a Drop Zone from; callers
    /// decide what a pointer event means in that state instead of inspecting an
    /// empty projection that pretends to be Space.
    pub fn current_space_view(&self) -> Option<KnownSpaceView<'_>> {
        self.model.spaces.current_view()
    }

    /// The Focus Owner the current Known Space stores, or [`FocusOwner::None`]
    /// while no Known Space is active.
    ///
    /// This is the stored owner, not a legalized one: a command that focused a
    /// Floating entry reports that entry back even before it enters the layer.
    pub fn focus_owner(&self) -> FocusOwner {
        self.model.spaces.focus_owner()
    }

    pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner {
        self.model.focus_owner_for_space(space)
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree> {
        self.model.tree_for_space(space)
    }

    pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer> {
        self.model.floating_layer_for_space(space)
    }

    pub fn layout_memory_for_space(&self, space: SpaceId) -> Option<&LayoutMemory> {
        self.model.layout_memory_for_space(space)
    }

    /// Windows managed by any Known Space, in either layer.
    pub fn managed_window_ids(&self) -> Vec<WindowId> {
        self.model.all_managed_window_ids()
    }

    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        self.model.parked_window_ids()
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.model.parks_real_window(window_id)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId> {
        self.model.window_ids_for_space(space)
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool {
        self.model.contains_window_in_space(space, window_id)
    }

    pub fn is_floating_container(&self, window_id: WindowId) -> bool {
        self.model.is_floating_container(window_id)
    }

    pub fn insert_floating_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
    ) -> bool {
        self.model
            .insert_floating_into_initialized_space(space, window_id)
    }

    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        self.model.switch_space(space)
    }

    pub fn ensure_space(&mut self, space: SpaceId) {
        self.model.ensure_space(space);
    }

    pub fn forget_from_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) {
        self.model.forget_from_other_spaces(window_id, keep);
    }

    pub fn initialized_spaces(&self) -> Vec<SpaceId> {
        self.model.initialized_spaces()
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) {
        self.model.remove_from_space(space, window_id);
    }

    pub fn insert_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        screen_bounds: Rect,
    ) -> bool {
        self.model
            .insert_into_initialized_space(space, window_id, screen_bounds)
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.model.container_window_ids(space, container_id)
    }

    pub fn container_space(&self, container_id: ContainerId) -> Option<SpaceId> {
        self.model.container_space(container_id)
    }

    pub fn window_space(&self, window_id: WindowId) -> Option<SpaceId> {
        self.model.window_space(window_id)
    }

    pub fn move_container_to_space(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container_id: ContainerId,
        target_bounds: Rect,
        follow: bool,
    ) -> ContainerSpaceMoveOutcome {
        self.model.move_container_to_space(
            source_space,
            target_space,
            container_id,
            target_bounds,
            follow,
        )
    }

    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) {
        self.model.set_tree_root(root);
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) {
        self.model.set_focused_node(node_id);
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) {
        self.model
            .adjust_ratio(split_id, child_index, delta, min_size, parent_rect);
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        self.model.swap_windows(first, second)
    }

    pub fn clear_layout_memory(&mut self) {
        self.model.clear_layout_memory();
    }

    pub fn update_layout_config(&mut self, update: impl FnOnce(&mut LayoutConfig)) {
        self.model.update_layout_config(update);
    }

    pub fn apply_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.model
            .apply_layout(screen_bounds, desktop, writer, diagnostics, standins)
    }

    pub fn apply_interactive_layout(
        &mut self,
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.model
            .apply_interactive_layout(screen_bounds, writer, diagnostics, standins)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContainerSwapOutcome, ContainerSwapRejection, EngineCommand, EngineCommandResult,
        EngineState, LayoutCommandStatus,
    };
    use crate::{
        ContainerId, ContainerNode, FocusCommand, FocusDirection, FocusOwner,
        KnownSpaceSwitchOutcome, LayoutConfig, LiveWindow, NodeId, Point, Rect, Size, SpaceId,
        SplitOrientation, WindowClass, WindowId, drag_target_at, split_handle_placements,
    };

    /// A Known Space must be created before it can become current.
    fn engine_in_space(space: SpaceId) -> EngineState {
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.ensure_space(space);
        engine.switch_space(space);
        engine
    }

    #[test]
    fn toggle_is_one_unified_command_and_starts_enabled() {
        let mut engine = EngineState::new(LayoutConfig::default());
        assert!(engine.tiling_enabled());
        assert_eq!(
            engine.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: true
            }
        );
    }

    #[test]
    fn layout_command_reports_changed_and_unchanged_without_resetting_ratios() {
        let mut engine = engine_in_space(SpaceId(1));
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::Split {
            id: NodeId(3),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_a.clone(), leaf_b],
            ratios: vec![0.25, 0.75],
        };
        engine.set_tree_root(Some(root));
        engine.set_focused_node(Some(leaf_a.id()));

        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Changed,
                orientation: SplitOrientation::Vertical,
            }
        );
        assert_eq!(
            engine.model().tree().root().unwrap().ratios(),
            &[0.25, 0.75]
        );
        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Unchanged,
                orientation: SplitOrientation::Vertical,
            }
        );
    }

    #[test]
    fn switching_spaces_parks_and_restores_the_exact_tree_and_ratios() {
        let mut engine = engine_in_space(SpaceId(1));
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::Split {
            id: NodeId(3),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_a.clone(), leaf_b],
            ratios: vec![0.3, 0.7],
        };
        engine.set_tree_root(Some(root.clone()));

        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        assert_eq!(engine.current_space(), Some(SpaceId(2)));
        assert!(engine.model().tree().all_window_ids().is_empty());
        engine.insert_into_initialized_space(
            SpaceId(2),
            WindowId(3),
            Rect::new(0.0, 0.0, 100.0, 100.0),
        );

        engine.switch_space(SpaceId(1));
        assert_eq!(engine.current_space(), Some(SpaceId(1)));
        assert_eq!(engine.model().tree().root(), Some(&root));
        assert_eq!(
            engine.tree_for_space(SpaceId(2)).unwrap().all_window_ids(),
            vec![WindowId(3)]
        );
    }

    fn focusable_engine() -> EngineState {
        let mut engine = engine_in_space(SpaceId(1));
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let leaf_c = ContainerNode::leaf(NodeId(3), WindowId(3));
        let vertical = ContainerNode::split(
            NodeId(4),
            SplitOrientation::Vertical,
            vec![leaf_b, leaf_c],
            None,
        );
        let root = ContainerNode::split(
            NodeId(5),
            SplitOrientation::Horizontal,
            vec![leaf_a, vertical],
            None,
        );
        engine.set_tree_root(Some(root));
        engine
    }

    fn focus(engine: &mut EngineState, command: FocusCommand) -> EngineCommandResult {
        engine.execute(EngineCommand::Focus {
            command,
            floating_entry: None,
        })
    }

    #[test]
    fn focus_commands_share_the_engine_entry_and_maintain_one_owner() {
        let mut engine = focusable_engine();

        assert!(matches!(
            focus(&mut engine, FocusCommand::Right),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(2)),
                focused_window: Some(WindowId(2)),
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Down),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(3)),
                focused_window: Some(WindowId(3)),
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Parent),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(4)),
                focused_window: None,
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Child),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(3)),
                focused_window: Some(WindowId(3)),
                ..
            }
        ));
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(3)));
    }

    #[test]
    fn floating_and_tiling_commands_switch_one_owner_without_losing_tree_focus() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);

        let result = engine.execute(EngineCommand::Focus {
            command: FocusCommand::Floating,
            floating_entry: Some(WindowId(77)),
        });
        assert!(matches!(
            result,
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(77)),
                focused_window: Some(WindowId(77)),
                ..
            }
        ));

        assert!(matches!(
            focus(&mut engine, FocusCommand::Tiling),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(2)),
                focused_window: Some(WindowId(2)),
                ..
            }
        ));

        engine.execute(EngineCommand::Focus {
            command: FocusCommand::Floating,
            floating_entry: Some(WindowId(77)),
        });
        assert!(matches!(
            focus(&mut engine, FocusCommand::Parent),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(2)),
                ..
            }
        ));
    }

    #[test]
    fn floating_without_an_entry_point_is_a_stable_noop() {
        let mut engine = focusable_engine();
        assert!(matches!(
            focus(&mut engine, FocusCommand::Floating),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(1)),
                focused_window: Some(WindowId(1)),
                ..
            }
        ));
    }

    #[test]
    fn disappearing_windows_and_an_empty_tree_never_leave_a_dangling_owner() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);
        engine.remove_window(WindowId(2));
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(1)));

        engine.remove_window(WindowId(1));
        engine.remove_window(WindowId(3));
        assert_eq!(engine.model().focus_owner(), FocusOwner::None);
        assert_eq!(engine.focused_window_id(), None);
        assert!(engine.model().tree().root().is_none());
    }

    #[test]
    fn switching_spaces_restores_a_focus_owner_that_belongs_to_the_current_tree() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);
        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        assert_eq!(engine.model().focus_owner(), FocusOwner::None);
        engine.switch_space(SpaceId(1));
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(2)));
    }

    #[test]
    fn floating_focus_uses_mru_and_preserves_the_last_tiling_owner() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);
        engine.add_floating_window(WindowId(71));
        engine.add_floating_window(WindowId(72));
        engine.add_floating_window(WindowId(73));
        engine.touch_floating_recency(WindowId(71));

        assert!(matches!(
            focus(&mut engine, FocusCommand::Floating),
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(71)),
                focused_window: Some(WindowId(71)),
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Right),
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(72)),
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Up),
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(72)),
                changed: false,
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Tiling),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(NodeId(2)),
                focused_window: Some(WindowId(2)),
                ..
            }
        ));
        assert!(matches!(
            focus(&mut engine, FocusCommand::Floating),
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(72)),
                ..
            }
        ));
    }

    #[test]
    fn toggle_floating_moves_the_last_leaf_out_and_back_in() {
        let mut engine = engine_in_space(SpaceId(1));
        engine.retile(&[WindowId(55)], Rect::new(0.0, 0.0, 800.0, 600.0));

        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Floating),
            }
        );
        assert!(engine.model().tree().all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(55)]);
        assert_eq!(
            engine.model().focus_owner(),
            FocusOwner::Floating(WindowId(55))
        );

        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Tiled),
            }
        );
        assert_eq!(engine.model().tree().all_window_ids(), vec![WindowId(55)]);
        assert!(engine.model().floating_layer().is_empty());
        assert_eq!(engine.focused_window_id(), Some(WindowId(55)));
    }

    #[test]
    fn dropping_the_focused_float_falls_back_to_the_mru_survivor() {
        let mut engine = engine_in_space(SpaceId(1));
        engine.add_floating_window(WindowId(1));
        engine.add_floating_window(WindowId(2));
        focus(&mut engine, FocusCommand::Floating);
        assert_eq!(
            engine.model().focus_owner(),
            FocusOwner::Floating(WindowId(2))
        );

        engine.remove_window(WindowId(2));
        assert_eq!(
            engine.model().focus_owner(),
            FocusOwner::Floating(WindowId(1))
        );
        assert_eq!(engine.focused_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn dropping_the_last_float_falls_back_to_the_tree_focus() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);
        engine.add_floating_window(WindowId(77));
        focus(&mut engine, FocusCommand::Floating);
        engine.remove_window(WindowId(77));
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(2)));
        assert_eq!(engine.focused_window_id(), Some(WindowId(2)));
    }

    #[test]
    fn explicit_swap_reports_missing_same_and_overlapping_containers() {
        let mut engine = focusable_engine();
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: crate::ContainerId::tiling(NodeId(999)),
                container_b: crate::ContainerId::tiling(NodeId(1)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: crate::ContainerId::tiling(NodeId(1)),
                container_b: crate::ContainerId::tiling(NodeId(1)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::SameContainer),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: crate::ContainerId::tiling(NodeId(5)),
                container_b: crate::ContainerId::tiling(NodeId(1)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(
                    ContainerSwapRejection::OverlappingSubtrees,
                ),
            }
        );
    }

    #[test]
    fn swap_rejects_floating_and_cross_tree_containers() {
        let mut engine = focusable_engine();
        engine.add_floating_window(WindowId(77));
        engine.focus_floating_window(WindowId(77));
        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Left)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(
                    ContainerSwapRejection::UnsupportedContainer,
                ),
            }
        );

        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.set_tree_root(Some(ContainerNode::leaf(NodeId(100), WindowId(100))));
        engine.switch_space(SpaceId(1));
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: crate::ContainerId::tiling(NodeId(1)),
                container_b: crate::ContainerId::tiling(NodeId(100)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::CrossTree),
            }
        );
    }

    #[test]
    fn window_swap_descends_focused_split_and_swaps_only_leaf_windows() {
        let mut engine = focusable_engine();
        engine.set_focused_node(Some(NodeId(4)));

        assert_eq!(
            engine.execute(EngineCommand::SwapWindow(FocusDirection::Left)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Swapped {
                    container_a: NodeId(2),
                    container_b: NodeId(1),
                },
            }
        );
        assert_eq!(
            engine.model().tree().all_window_ids(),
            vec![WindowId(2), WindowId(1), WindowId(3)]
        );
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(2)));
    }

    #[test]
    fn swap_commands_share_the_tree_mutation_entry() {
        let mut engine = focusable_engine();
        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Swapped {
                    container_a: NodeId(1),
                    container_b: NodeId(4),
                },
            }
        );
        assert_eq!(
            engine.model().tree().all_window_ids(),
            vec![WindowId(2), WindowId(3), WindowId(1)]
        );

        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: crate::ContainerId::tiling(NodeId(1)),
                container_b: crate::ContainerId::tiling(NodeId(3)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Swapped {
                    container_a: NodeId(1),
                    container_b: NodeId(3),
                },
            }
        );
        assert_eq!(
            engine.model().tree().all_window_ids(),
            vec![WindowId(2), WindowId(1), WindowId(3)]
        );
    }

    fn live_window(id: WindowId, subrole: Option<&str>, is_resizable: bool) -> LiveWindow {
        LiveWindow {
            window: crate::Window {
                id,
                pid: crate::ProcessId(999),
                app_name: Some("Synthetic".into()),
                layer: crate::WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
            },
            frame: Some(Rect::new(20.0, 20.0, 400.0, 300.0)),
            title: Some("Synthetic".into()),
            subrole: subrole.map(str::to_owned),
            is_movable: true,
            is_resizable,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    #[test]
    fn reconciliation_classifies_dialogs_outside_the_tree_and_standard_windows_inside_it() {
        let mut engine = engine_in_space(SpaceId(1));
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let dialog = live_window(WindowId(1), Some(&["AX", "Dialog"].concat()), true);
        assert_eq!(
            engine.reconcile_live_window(&dialog, bounds),
            WindowClass::Floating
        );
        assert!(engine.model().tree().all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);

        let standard = live_window(WindowId(2), Some(&["AX", "StandardWindow"].concat()), true);
        assert_eq!(
            engine.reconcile_live_window(&standard, bounds),
            WindowClass::Tiled
        );
        assert_eq!(engine.model().tree().all_window_ids(), vec![WindowId(2)]);
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn a_subrole_change_moves_a_window_across_the_layer_boundary() {
        let mut engine = engine_in_space(SpaceId(1));
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standard = live_window(WindowId(1), Some(&["AX", "StandardWindow"].concat()), true);
        engine.reconcile_live_window(&standard, bounds);
        assert_eq!(engine.model().tree().all_window_ids(), vec![WindowId(1)]);

        let dialog = live_window(WindowId(1), Some(&["AX", "Dialog"].concat()), true);
        engine.reconcile_live_window(&dialog, bounds);
        assert!(engine.model().tree().all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn a_user_floated_standard_window_stays_floating_during_reconciliation() {
        let mut engine = engine_in_space(SpaceId(1));
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standard = live_window(WindowId(1), Some(&["AX", "StandardWindow"].concat()), true);
        engine.reconcile_live_window(&standard, bounds);
        engine.execute(EngineCommand::ToggleFloating);
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);

        assert_eq!(
            engine.reconcile_live_window(&standard, bounds),
            WindowClass::Floating
        );
        assert!(engine.model().tree().all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn managed_membership_includes_retained_space_trees_and_floating_windows() {
        let mut engine = focusable_engine();
        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.add_floating_window(WindowId(8));
        assert!(engine.model().tree().all_window_ids().is_empty());
        assert_eq!(
            engine.model().all_managed_window_ids(),
            vec![WindowId(1), WindowId(2), WindowId(3), WindowId(8)]
        );
        assert!(engine.model().contains_window(WindowId(2)));
        assert!(engine.model().contains_window(WindowId(8)));
    }

    /// Every command that needs the current Known Space reports a value instead
    /// of creating one, and no command may populate Known Spaces on its own.
    #[test]
    fn commands_that_need_an_active_known_space_report_a_result_and_create_none() {
        let mut engine = EngineState::new(LayoutConfig::default());
        assert_eq!(engine.current_space(), None);

        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating { layer: None }
        );
        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Unchanged,
                orientation: SplitOrientation::Vertical,
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            }),
            EngineCommandResult::Focused {
                command: FocusCommand::Right,
                owner: FocusOwner::None,
                focused_window: None,
                changed: false,
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::SwapWindow(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoFocusedContainer),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: ContainerId::tiling(NodeId(1)),
                container_b: ContainerId::tiling(NodeId(2)),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        );

        assert!(
            engine.initialized_spaces().is_empty(),
            "no command may create a Known Space"
        );
        assert_eq!(engine.current_space(), None);
    }

    /// `Layout` reports the status of the current Known Space's own Tree: a
    /// split in a neighbouring Space must not make this Space look orientable.
    #[test]
    fn layout_status_comes_from_the_current_known_space_tree() {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.ensure_space(SpaceId(1));
        engine.switch_space(SpaceId(1));
        engine.retile(&[WindowId(1)], bounds);

        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.retile(&[WindowId(9), WindowId(10)], bounds);

        engine.switch_space(SpaceId(1));
        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Unchanged,
                orientation: SplitOrientation::Vertical,
            },
            "a single leaf cannot change orientation"
        );
        assert_eq!(
            engine.tree_for_space(SpaceId(2)).unwrap().all_window_ids(),
            vec![WindowId(9), WindowId(10)],
            "the neighbouring Space keeps its Tree"
        );

        engine.retile(&[WindowId(1), WindowId(2)], bounds);
        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Changed,
                orientation: SplitOrientation::Vertical,
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Unchanged,
                orientation: SplitOrientation::Vertical,
            }
        );
        let current = engine.model().tree().root().expect("the split survives");
        assert_eq!(current.orientation(), Some(SplitOrientation::Vertical));
        assert_eq!(current.ratios(), &[0.5, 0.5]);
    }

    /// Focus and the Tiling/Floating toggle act on the current Known Space's own
    /// Tree, Floating Layer and Focus Owner, and leave the other Space alone.
    #[test]
    fn focus_and_floating_commands_run_inside_the_current_known_space() {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.ensure_space(SpaceId(1));
        engine.switch_space(SpaceId(1));
        engine.retile(&[WindowId(1), WindowId(2)], bounds);

        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.retile(&[WindowId(9), WindowId(10)], bounds);
        let other_space_windows = engine.window_ids_for_space(SpaceId(2));
        let other_space_focus = engine.focus_owner_for_space(SpaceId(2));

        engine.switch_space(SpaceId(1));
        assert!(matches!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            }),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(_),
                focused_window: Some(WindowId(2)),
                changed: true,
                ..
            }
        ));
        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Floating),
            }
        );
        assert_eq!(
            engine.model().tree().all_window_ids(),
            vec![WindowId(1)],
            "the focused window left this Space's Tree"
        );
        assert_eq!(
            engine.model().floating_layer().order(),
            &[WindowId(2)],
            "it floats in this Space's Floating Layer"
        );
        assert_eq!(engine.focused_window_id(), Some(WindowId(2)));
        assert_eq!(
            engine.window_ids_for_space(SpaceId(2)),
            other_space_windows,
            "the neighbouring Space keeps its members"
        );
        assert_eq!(
            engine.focus_owner_for_space(SpaceId(2)),
            other_space_focus,
            "the neighbouring Space keeps its Focus Owner"
        );

        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Tiled),
            }
        );
        assert_eq!(
            engine.model().tree().all_window_ids(),
            vec![WindowId(1), WindowId(2)]
        );
        assert!(engine.model().floating_layer().is_empty());

        assert_eq!(
            engine.switch_space(SpaceId(2)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_eq!(engine.focused_window_id(), Some(WindowId(9)));
    }

    /// Swap commands answer with the same rejections while their container
    /// identity now comes from the Known Space that owns it.
    #[test]
    fn swap_commands_report_known_space_rejections() {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.ensure_space(SpaceId(1));
        engine.switch_space(SpaceId(1));
        engine.retile(&[WindowId(1), WindowId(2)], bounds);
        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.retile(&[WindowId(9)], bounds);
        engine.switch_space(SpaceId(1));

        let current_node = engine
            .tree_for_space(SpaceId(1))
            .unwrap()
            .find_leaf(WindowId(1))
            .expect("the current Space owns that leaf")
            .0;
        let other_space_node = engine
            .tree_for_space(SpaceId(2))
            .unwrap()
            .find_leaf(WindowId(9))
            .expect("the neighbouring Space owns that leaf")
            .0;
        assert_eq!(
            engine.execute(EngineCommand::SwapContainers {
                container_a: ContainerId::tiling(current_node),
                container_b: ContainerId::tiling(other_space_node),
            }),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::CrossTree),
            }
        );

        engine.add_floating_window(WindowId(70));
        assert!(matches!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Floating,
                floating_entry: Some(WindowId(70)),
            }),
            EngineCommandResult::Focused {
                owner: FocusOwner::Floating(WindowId(70)),
                ..
            }
        ));
        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(
                    ContainerSwapRejection::UnsupportedContainer,
                ),
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::SwapWindow(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Rejected(
                    ContainerSwapRejection::UnsupportedContainer,
                ),
            }
        );
    }

    /// Two windows side by side under one horizontal split.
    fn horizontal_pair(
        root_id: NodeId,
        left_id: NodeId,
        right_id: NodeId,
        left: WindowId,
        right: WindowId,
    ) -> ContainerNode {
        ContainerNode::split(
            root_id,
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(left_id, left),
                ContainerNode::leaf(right_id, right),
            ],
            Some(vec![0.5, 0.5]),
        )
    }

    #[test]
    fn pointer_reads_resolve_against_the_current_known_space_projection() {
        let bounds = Rect::new(0.0, 0.0, 1_000.0, 800.0);
        let drop_zone = Size::new(80.0, 80.0);
        let mut engine = engine_in_space(SpaceId(7));
        engine.set_tree_root(Some(horizontal_pair(
            NodeId(10),
            NodeId(11),
            NodeId(12),
            WindowId(1),
            WindowId(2),
        )));

        engine.ensure_space(SpaceId(8));
        engine.switch_space(SpaceId(8));
        engine.set_tree_root(Some(horizontal_pair(
            NodeId(20),
            NodeId(21),
            NodeId(22),
            WindowId(3),
            WindowId(4),
        )));
        engine.set_focused_node(Some(NodeId(21)));

        let before = engine.clone();
        let view = engine
            .current_space_view()
            .expect("the current Known Space is readable");
        assert_eq!(view.tree().all_window_ids(), vec![WindowId(3), WindowId(4)]);
        assert_eq!(
            view.layout_memory(),
            engine.layout_memory_for_space(SpaceId(8)).unwrap()
        );
        assert_eq!(view.focus_owner(), FocusOwner::Tiling(NodeId(21)));
        assert_eq!(engine.focus_owner(), FocusOwner::Tiling(NodeId(21)));
        assert_eq!(
            engine, before,
            "reading the projection must not change the engine"
        );

        // Drag to Swap resolves its Drop Zone through the projection, so a pointer
        // over the background Space's first slot belongs to the current Space.
        let target = drag_target_at(
            view.tree(),
            view.layout_memory(),
            Point::new(100.0, 100.0),
            WindowId(99),
            bounds,
            bounds,
            drop_zone,
        )
        .expect("the current Space's first slot is a drop target");
        assert_eq!(target.window_id, WindowId(3));

        // Split handles come from the same projection and follow the switch.
        assert_eq!(split_handle_placements(view.tree(), bounds).len(), 1);

        engine.switch_space(SpaceId(7));
        let view = engine.current_space_view().unwrap();
        assert_eq!(view.tree().all_window_ids(), vec![WindowId(1), WindowId(2)]);
        assert_eq!(
            drag_target_at(
                view.tree(),
                view.layout_memory(),
                Point::new(100.0, 100.0),
                WindowId(99),
                bounds,
                bounds,
                drop_zone,
            )
            .expect("the background Space keeps its own drop target")
            .window_id,
            WindowId(1)
        );

        // No active Known Space means no projection at all, not an empty one.
        let empty = EngineState::new(LayoutConfig::default());
        assert!(empty.current_space_view().is_none());
        assert_eq!(empty.focus_owner(), FocusOwner::None);
    }
}
