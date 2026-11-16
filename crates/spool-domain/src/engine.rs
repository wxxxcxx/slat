//! Shared engine command entry for daemon and future migrated commands.

use crate::{ContainerTree, LayoutConfig, LayoutMemory, Rect, SplitOrientation, WindowId};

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
}

impl WindowModel {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            tree: ContainerTree::new(config),
            layout_memory: LayoutMemory::default(),
            tiling_enabled: true,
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
}

#[cfg(test)]
mod tests {
    use super::{EngineCommand, EngineCommandResult, EngineState, LayoutCommandStatus};
    use crate::{ContainerNode, LayoutConfig, NodeId, SplitOrientation, WindowId};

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
}
