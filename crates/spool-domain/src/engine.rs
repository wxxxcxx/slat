//! Shared engine command entry for daemon and future migrated commands.

use crate::{ContainerTree, LayoutConfig, LayoutMemory, Rect, SpaceId, SplitOrientation, WindowId};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCommand {
    Toggle,
    Layout(SplitOrientation),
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
pub enum EngineCommandResult {
    Toggled {
        tiling_enabled: bool,
    },
    Layout {
        status: LayoutCommandStatus,
        orientation: SplitOrientation,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowModel {
    pub tree: ContainerTree,
    pub layout_memory: LayoutMemory,
    tiling_enabled: bool,
    current_space: Option<SpaceId>,
    space_trees: BTreeMap<SpaceId, ContainerTree>,
}

impl WindowModel {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            tree: ContainerTree::new(config),
            layout_memory: LayoutMemory::default(),
            tiling_enabled: true,
            current_space: None,
            space_trees: BTreeMap::new(),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.tree.insert_dwindle(window_ids, screen_bounds);
        self.layout_memory.clear();
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.tree.focused_window_id()
    }

    pub const fn current_space(&self) -> Option<SpaceId> {
        self.current_space
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree> {
        if self.current_space == Some(space) {
            Some(&self.tree)
        } else {
            self.space_trees.get(&space)
        }
    }

    pub fn switch_space(&mut self, space: SpaceId) {
        if self.current_space == Some(space) {
            return;
        }
        if let Some(current) = self.current_space {
            self.space_trees.insert(current, self.tree.clone());
        }
        self.tree = self
            .space_trees
            .remove(&space)
            .unwrap_or_else(|| ContainerTree::new(self.tree.config.clone()));
        self.current_space = Some(space);
        self.layout_memory.clear();
    }

    pub fn forget_from_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) {
        for (space, tree) in &mut self.space_trees {
            if *space != keep {
                tree.remove(window_id);
            }
        }
    }

    pub fn initialized_spaces(&self) -> Vec<SpaceId> {
        let mut spaces: Vec<_> = self.space_trees.keys().copied().collect();
        if let Some(current) = self.current_space {
            spaces.push(current);
        }
        spaces.sort_unstable();
        spaces.dedup();
        spaces
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) {
        if self.current_space == Some(space) {
            self.tree.remove(window_id);
            self.layout_memory.forget(window_id);
        } else if let Some(tree) = self.space_trees.get_mut(&space) {
            tree.remove(window_id);
        }
    }

    pub fn insert_into_initialized_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        screen_bounds: Rect,
    ) -> bool {
        if self.current_space == Some(space) {
            if self.tree.find_leaf(window_id).is_none() {
                self.tree.insert(window_id, screen_bounds);
            }
            return true;
        }
        if let Some(tree) = self.space_trees.get_mut(&space) {
            if tree.find_leaf(window_id).is_none() {
                tree.insert(window_id, screen_bounds);
            }
            return true;
        }
        false
    }

    fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        match command {
            EngineCommand::Toggle => {
                self.tiling_enabled = !self.tiling_enabled;
                if !self.tiling_enabled {
                    self.layout_memory.clear();
                }
                EngineCommandResult::Toggled {
                    tiling_enabled: self.tiling_enabled,
                }
            }
            EngineCommand::Layout(orientation) => {
                let changed = self.tree.set_orientation(orientation);
                EngineCommandResult::Layout {
                    status: if changed {
                        LayoutCommandStatus::Changed
                    } else {
                        LayoutCommandStatus::Unchanged
                    },
                    orientation,
                }
            }
        }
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

    pub fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        self.model.execute(command)
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.model.retile(window_ids, screen_bounds);
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.model.focused_window_id()
    }

    pub const fn current_space(&self) -> Option<SpaceId> {
        self.model.current_space()
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree> {
        self.model.tree_for_space(space)
    }

    pub fn switch_space(&mut self, space: SpaceId) {
        self.model.switch_space(space);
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
}

#[cfg(test)]
mod tests {
    use super::{EngineCommand, EngineCommandResult, EngineState, LayoutCommandStatus};
    use crate::{ContainerNode, LayoutConfig, NodeId, Rect, SpaceId, SplitOrientation, WindowId};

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
        let mut engine = EngineState::new(LayoutConfig::default());
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::Split {
            id: NodeId(3),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_a.clone(), leaf_b],
            ratios: vec![0.25, 0.75],
        };
        engine.model_mut().tree.set_root(Some(root));
        engine.model_mut().tree.set_focused_node(Some(leaf_a.id()));

        assert_eq!(
            engine.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: LayoutCommandStatus::Changed,
                orientation: SplitOrientation::Vertical,
            }
        );
        assert_eq!(engine.model().tree.root().unwrap().ratios(), &[0.25, 0.75]);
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
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.switch_space(SpaceId(1));
        let leaf_a = ContainerNode::leaf(NodeId(1), WindowId(1));
        let leaf_b = ContainerNode::leaf(NodeId(2), WindowId(2));
        let root = ContainerNode::Split {
            id: NodeId(3),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_a.clone(), leaf_b],
            ratios: vec![0.3, 0.7],
        };
        engine.model_mut().tree.set_root(Some(root.clone()));

        engine.switch_space(SpaceId(2));
        assert_eq!(engine.current_space(), Some(SpaceId(2)));
        assert!(engine.model().tree.all_window_ids().is_empty());
        engine
            .model_mut()
            .tree
            .insert(WindowId(3), Rect::new(0.0, 0.0, 100.0, 100.0));

        engine.switch_space(SpaceId(1));
        assert_eq!(engine.current_space(), Some(SpaceId(1)));
        assert_eq!(engine.model().tree.root(), Some(&root));
        assert_eq!(
            engine.tree_for_space(SpaceId(2)).unwrap().all_window_ids(),
            vec![WindowId(3)]
        );
    }
}
