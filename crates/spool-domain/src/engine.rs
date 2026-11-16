//! Shared engine command entry for daemon and future migrated commands.

use crate::{
    ContainerTree, FocusCommand, FocusOwner, LayoutConfig, LayoutMemory, Rect, SpaceId,
    SplitOrientation, WindowId,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCommand {
    Toggle,
    Layout(SplitOrientation),
    Focus {
        command: FocusCommand,
        floating_entry: Option<WindowId>,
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
pub enum EngineCommandResult {
    Toggled {
        tiling_enabled: bool,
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowModel {
    pub tree: ContainerTree,
    pub layout_memory: LayoutMemory,
    tiling_enabled: bool,
    current_space: Option<SpaceId>,
    space_trees: BTreeMap<SpaceId, ContainerTree>,
    focus_owner: FocusOwner,
}

impl WindowModel {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            tree: ContainerTree::new(config),
            layout_memory: LayoutMemory::default(),
            tiling_enabled: true,
            current_space: None,
            space_trees: BTreeMap::new(),
            focus_owner: FocusOwner::None,
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.tree.insert_dwindle(window_ids, screen_bounds);
        self.layout_memory.clear();
        self.synchronize_focus_from_tree();
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        match self.focus_owner {
            FocusOwner::Tiling(node_id) => self
                .tree
                .find_node(node_id)
                .and_then(|node| node.window_id()),
            FocusOwner::Floating(window_id) => Some(window_id),
            FocusOwner::None => None,
        }
    }

    pub const fn focus_owner(&self) -> FocusOwner {
        self.focus_owner
    }

    pub fn synchronize_focus_from_tree(&mut self) {
        self.focus_owner = self
            .tree
            .focused_node_id()
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
    }

    pub fn remove_window(&mut self, window_id: WindowId) {
        self.tree.remove(window_id);
        self.synchronize_focus_from_tree();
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
        self.synchronize_focus_from_tree();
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
            self.synchronize_focus_from_tree();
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
            self.synchronize_focus_from_tree();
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
            EngineCommand::Focus {
                command,
                floating_entry,
            } => {
                let changed = self.execute_focus(command, floating_entry);
                EngineCommandResult::Focused {
                    command,
                    owner: self.focus_owner,
                    focused_window: self.focused_window_id(),
                    changed,
                }
            }
        }
    }

    fn execute_focus(&mut self, command: FocusCommand, floating_entry: Option<WindowId>) -> bool {
        let previous = self.focus_owner;

        if self.focus_owner.is_floating() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) = floating_entry {
                        self.focus_owner = FocusOwner::Floating(window_id);
                    }
                }
                FocusCommand::Tiling | FocusCommand::Parent | FocusCommand::Child => {
                    self.synchronize_focus_from_tree();
                }
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev => {}
            }
            return self.focus_owner != previous;
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) = floating_entry {
                    self.focus_owner = FocusOwner::Floating(window_id);
                }
            }
            FocusCommand::Tiling => self.synchronize_focus_from_tree(),
            FocusCommand::Left | FocusCommand::Right | FocusCommand::Up | FocusCommand::Down => {
                self.tree
                    .focus_direction(command.direction().expect("directional focus command"));
                self.synchronize_focus_from_tree();
            }
            FocusCommand::Parent => {
                self.tree.focus_parent();
                self.synchronize_focus_from_tree();
            }
            FocusCommand::Child => {
                self.tree.focus_child();
                self.synchronize_focus_from_tree();
            }
            FocusCommand::Next => {
                self.tree.focus_next();
                self.synchronize_focus_from_tree();
            }
            FocusCommand::Prev => {
                self.tree.focus_prev();
                self.synchronize_focus_from_tree();
            }
        }
        self.focus_owner != previous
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

    pub fn remove_window(&mut self, window_id: WindowId) {
        self.model.remove_window(window_id);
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
    use crate::{
        ContainerNode, FocusCommand, FocusOwner, LayoutConfig, NodeId, Rect, SpaceId,
        SplitOrientation, WindowId,
    };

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

    fn focusable_engine() -> EngineState {
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.switch_space(SpaceId(1));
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
        engine.model_mut().tree.set_root(Some(root));
        engine.model_mut().synchronize_focus_from_tree();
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
        assert!(engine.model().tree.root().is_none());
    }

    #[test]
    fn switching_spaces_restores_a_focus_owner_that_belongs_to_the_current_tree() {
        let mut engine = focusable_engine();
        focus(&mut engine, FocusCommand::Right);
        engine.switch_space(SpaceId(2));
        assert_eq!(engine.model().focus_owner(), FocusOwner::None);
        engine.switch_space(SpaceId(1));
        assert_eq!(engine.model().focus_owner(), FocusOwner::Tiling(NodeId(2)));
    }
}
