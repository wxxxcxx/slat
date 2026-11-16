//! Shared engine command entry for daemon and future migrated commands.

use crate::{
    ContainerTree, FloatingLayer, FocusCommand, FocusDirection, FocusOwner, LayoutConfig,
    LayoutMemory, LiveWindow, Rect, SpaceId, SplitOrientation, WindowClass, WindowFacts, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};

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
    SwapWindows {
        window_a: WindowId,
        window_b: WindowId,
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
        windows: Option<(WindowId, WindowId)>,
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
    floating_layer: FloatingLayer,
    user_floating: BTreeSet<WindowId>,
    screen_bounds: Rect,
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
            floating_layer: FloatingLayer::new(),
            user_floating: BTreeSet::new(),
            screen_bounds: Rect::default(),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) {
        self.screen_bounds = screen_bounds;
        let tiled: Vec<_> = window_ids
            .iter()
            .copied()
            .filter(|window_id| !self.floating_layer.contains(*window_id))
            .collect();
        self.tree.insert_dwindle(&tiled, screen_bounds);
        self.layout_memory.clear();
        if self.focus_owner.is_floating()
            && self
                .focus_owner
                .floating_window_id()
                .is_some_and(|window_id| !self.floating_layer.contains(window_id))
        {
            self.recover_lost_floating_focus();
        } else if !self.focus_owner.is_floating() {
            self.synchronize_focus_from_tree();
        }
    }

    pub const fn floating_layer(&self) -> &FloatingLayer {
        &self.floating_layer
    }

    pub fn floating_layer_mut(&mut self) -> &mut FloatingLayer {
        &mut self.floating_layer
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) {
        if self.tree.find_leaf(window_id).is_some() {
            self.tree.remove(window_id);
        }
        self.floating_layer.add(window_id);
        self.user_floating.insert(window_id);
    }

    pub fn reconcile_live_window(&mut self, live: &LiveWindow, screen_bounds: Rect) -> WindowClass {
        self.screen_bounds = screen_bounds;
        let window_id = live.id();
        let facts = WindowFacts::from(live);
        let class = if self.user_floating.contains(&window_id) {
            let class = WindowClass::Floating;
            self.floating_layer
                .record_class(window_id, class, facts, live.is_resizable);
            class
        } else {
            self.floating_layer
                .classify(window_id, facts, live.is_resizable)
        };

        let was_tree_focus = self
            .focus_owner
            .tiling_node_id()
            .is_some_and(|_| self.tree.find_leaf(window_id).is_some());
        match class {
            WindowClass::Tiled => {
                let was_floating = self.floating_layer.contains(window_id);
                let previous_tree_focus = self.tree.focused_node_id();
                self.user_floating.remove(&window_id);
                self.floating_layer.remove(window_id);
                if self.tree.find_leaf(window_id).is_none() {
                    self.tree.insert(window_id, screen_bounds);
                    self.layout_memory.forget(window_id);
                    if was_floating {
                        self.synchronize_focus_from_tree();
                    } else if let Some(previous) = previous_tree_focus
                        && self.tree.find_node(previous).is_some()
                    {
                        self.tree.set_focused_node(Some(previous));
                    } else if self.focus_owner == FocusOwner::None {
                        self.synchronize_focus_from_tree();
                    }
                }
            }
            WindowClass::Floating => {
                if self.tree.find_leaf(window_id).is_some() {
                    self.tree.remove(window_id);
                    self.layout_memory.forget(window_id);
                }
                if !self.floating_layer.contains(window_id) {
                    self.floating_layer.add(window_id);
                }
                if was_tree_focus || self.focus_owner == FocusOwner::None {
                    self.focus_owner = FocusOwner::Floating(window_id);
                }
            }
            WindowClass::Ignored => {
                self.user_floating.remove(&window_id);
                self.tree.remove(window_id);
                self.floating_layer.remove(window_id);
            }
        }

        if self
            .focus_owner
            .floating_window_id()
            .is_some_and(|window_id| !self.floating_layer.contains(window_id))
        {
            self.recover_lost_floating_focus();
        }
        class
    }

    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        if self.floating_layer.contains(window_id) {
            self.floating_layer.touch_recency(window_id);
        }
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        if !self.floating_layer.contains(window_id) {
            return false;
        }
        self.focus_owner = FocusOwner::Floating(window_id);
        self.floating_layer.touch_recency(window_id);
        true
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
        let was_focused_float = self.focus_owner == FocusOwner::Floating(window_id);
        self.tree.remove(window_id);
        self.floating_layer.remove(window_id);
        self.user_floating.remove(&window_id);
        self.layout_memory.forget(window_id);
        if was_focused_float {
            self.recover_lost_floating_focus();
        } else if !self.focus_owner.is_floating() {
            self.synchronize_focus_from_tree();
        }
    }

    fn recover_lost_floating_focus(&mut self) {
        if let Some(window_id) = self.floating_layer.entry_point() {
            self.focus_owner = FocusOwner::Floating(window_id);
        } else {
            self.synchronize_focus_from_tree();
        }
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

    /// Membership across the current tree, every retained Space tree, and the
    /// floating layer. This answers the past-tense question "has Spool managed
    /// this window?" without consulting classification for an offscreen window.
    pub fn all_managed_window_ids(&self) -> Vec<WindowId> {
        let mut ids = self
            .tree
            .all_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        for tree in self.space_trees.values() {
            ids.extend(tree.all_window_ids());
        }
        ids.extend(self.floating_layer.order().iter().copied());
        ids.into_iter().collect()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.tree.find_leaf(window_id).is_some()
            || self
                .space_trees
                .values()
                .any(|tree| tree.find_leaf(window_id).is_some())
            || self.floating_layer.contains(window_id)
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
            let was_focused_float = self.focus_owner == FocusOwner::Floating(window_id);
            self.tree.remove(window_id);
            self.floating_layer.remove(window_id);
            self.layout_memory.forget(window_id);
            if was_focused_float {
                self.recover_lost_floating_focus();
            } else if !self.focus_owner.is_floating() {
                self.synchronize_focus_from_tree();
            }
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
            if self.floating_layer.contains(window_id) {
                return true;
            }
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
            EngineCommand::ToggleFloating => EngineCommandResult::ToggledFloating {
                layer: self.toggle_floating(),
            },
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
            EngineCommand::Swap(direction) => {
                let windows = self.tree.swap_direction(direction);
                EngineCommandResult::Swapped { windows }
            }
            EngineCommand::SwapWindows { window_a, window_b } => {
                self.tree.swap_windows(window_a, window_b);
                EngineCommandResult::Swapped {
                    windows: Some((window_a, window_b)),
                }
            }
        }
    }

    fn toggle_floating(&mut self) -> Option<WindowClass> {
        if let Some(window_id) = self.focus_owner.floating_window_id() {
            if !self.floating_layer.contains(window_id) {
                self.recover_lost_floating_focus();
                return None;
            }
            self.floating_layer.remove(window_id);
            self.user_floating.remove(&window_id);
            self.tree.insert(window_id, self.screen_bounds);
            self.layout_memory.forget(window_id);
            self.synchronize_focus_from_tree();
            return Some(WindowClass::Tiled);
        }

        let window_id = self
            .tree
            .focused_window_id()
            .or_else(|| self.tree.all_window_ids().first().copied())?;
        self.tree.remove(window_id);
        self.layout_memory.forget(window_id);
        self.floating_layer.add(window_id);
        self.user_floating.insert(window_id);
        self.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    fn execute_focus(&mut self, command: FocusCommand, floating_entry: Option<WindowId>) -> bool {
        let previous = self.focus_owner;

        if let Some(current_id) = self.focus_owner.floating_window_id() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) =
                        floating_entry.or_else(|| self.floating_layer.entry_point())
                    {
                        self.focus_owner = FocusOwner::Floating(window_id);
                        self.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Tiling | FocusCommand::Parent | FocusCommand::Child => {
                    self.synchronize_focus_from_tree();
                }
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down => {
                    if let Some(direction) = command.direction()
                        && let Some(window_id) =
                            self.floating_layer.neighbour(current_id, direction)
                    {
                        self.focus_owner = FocusOwner::Floating(window_id);
                        self.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Next => {
                    if let Some(window_id) = self
                        .floating_layer
                        .neighbour(current_id, crate::FocusDirection::Right)
                    {
                        self.focus_owner = FocusOwner::Floating(window_id);
                        self.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Prev => {
                    if let Some(window_id) = self
                        .floating_layer
                        .neighbour(current_id, crate::FocusDirection::Left)
                    {
                        self.focus_owner = FocusOwner::Floating(window_id);
                        self.floating_layer.touch_recency(window_id);
                    }
                }
            }
            return self.focus_owner != previous;
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) =
                    floating_entry.or_else(|| self.floating_layer.entry_point())
                {
                    self.focus_owner = FocusOwner::Floating(window_id);
                    self.floating_layer.touch_recency(window_id);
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
        ContainerNode, FocusCommand, FocusDirection, FocusOwner, LayoutConfig, LiveWindow, NodeId,
        Rect, SpaceId, SplitOrientation, WindowClass, WindowId,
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
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.switch_space(SpaceId(1));
        engine.retile(&[WindowId(55)], Rect::new(0.0, 0.0, 800.0, 600.0));

        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Floating),
            }
        );
        assert!(engine.model().tree.all_window_ids().is_empty());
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
        assert_eq!(engine.model().tree.all_window_ids(), vec![WindowId(55)]);
        assert!(engine.model().floating_layer().is_empty());
        assert_eq!(engine.focused_window_id(), Some(WindowId(55)));
    }

    #[test]
    fn dropping_the_focused_float_falls_back_to_the_mru_survivor() {
        let mut engine = EngineState::new(LayoutConfig::default());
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
    fn swap_commands_share_the_tree_mutation_entry() {
        let mut engine = focusable_engine();
        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                windows: Some((WindowId(1), WindowId(2))),
            }
        );
        assert_eq!(
            engine.model().tree.all_window_ids(),
            vec![WindowId(2), WindowId(1), WindowId(3)]
        );

        assert_eq!(
            engine.execute(EngineCommand::SwapWindows {
                window_a: WindowId(1),
                window_b: WindowId(3),
            }),
            EngineCommandResult::Swapped {
                windows: Some((WindowId(1), WindowId(3))),
            }
        );
        assert!(engine.model().tree.all_window_ids().contains(&WindowId(3)));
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
        let mut engine = EngineState::new(LayoutConfig::default());
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let dialog = live_window(WindowId(1), Some(&["AX", "Dialog"].concat()), true);
        assert_eq!(
            engine.reconcile_live_window(&dialog, bounds),
            WindowClass::Floating
        );
        assert!(engine.model().tree.all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);

        let standard = live_window(WindowId(2), Some(&["AX", "StandardWindow"].concat()), true);
        assert_eq!(
            engine.reconcile_live_window(&standard, bounds),
            WindowClass::Tiled
        );
        assert_eq!(engine.model().tree.all_window_ids(), vec![WindowId(2)]);
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn a_subrole_change_moves_a_window_across_the_layer_boundary() {
        let mut engine = EngineState::new(LayoutConfig::default());
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standard = live_window(WindowId(1), Some(&["AX", "StandardWindow"].concat()), true);
        engine.reconcile_live_window(&standard, bounds);
        assert_eq!(engine.model().tree.all_window_ids(), vec![WindowId(1)]);

        let dialog = live_window(WindowId(1), Some(&["AX", "Dialog"].concat()), true);
        engine.reconcile_live_window(&dialog, bounds);
        assert!(engine.model().tree.all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn a_user_floated_standard_window_stays_floating_during_reconciliation() {
        let mut engine = EngineState::new(LayoutConfig::default());
        let bounds = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let standard = live_window(WindowId(1), Some(&["AX", "StandardWindow"].concat()), true);
        engine.reconcile_live_window(&standard, bounds);
        engine.execute(EngineCommand::ToggleFloating);
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);

        assert_eq!(
            engine.reconcile_live_window(&standard, bounds),
            WindowClass::Floating
        );
        assert!(engine.model().tree.all_window_ids().is_empty());
        assert_eq!(engine.model().floating_layer().order(), &[WindowId(1)]);
    }

    #[test]
    fn managed_membership_includes_retained_space_trees_and_floating_windows() {
        let mut engine = focusable_engine();
        engine.switch_space(SpaceId(2));
        engine.add_floating_window(WindowId(8));
        assert!(engine.model().tree.all_window_ids().is_empty());
        assert_eq!(
            engine.model().all_managed_window_ids(),
            vec![WindowId(1), WindowId(2), WindowId(3), WindowId(8)]
        );
        assert!(engine.model().contains_window(WindowId(2)));
        assert!(engine.model().contains_window(WindowId(8)));
    }
}
