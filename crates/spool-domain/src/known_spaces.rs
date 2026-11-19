//! The current Known Space and every Known Space's complete engine state.

use crate::{
    ContainerId, ContainerNode, ContainerSwapOutcome, ContainerSwapRejection, ContainerTree,
    DiagnosticsReporting, FloatingLayer, FocusCommand, FocusDirection, FocusOwner, LayoutConfig,
    LayoutMemory, LayoutPassReport, LiveWindow, NodeId, Rect, Size, SpaceId, SplitOrientation,
    StandInPresenter, WindowClass, WindowFacts, WindowId, WindowReading, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};

/// Result of [`KnownSpaces::ensure_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceCreationOutcome {
    /// The Known Space did not exist and now owns an empty state.
    Created,
    /// The Known Space already existed; nothing changed.
    AlreadyKnown,
}

/// Result of [`KnownSpaces::switch_space`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownSpaceSwitchOutcome {
    /// The current Known Space changed.
    Switched,
    /// The requested Known Space was already current.
    AlreadyCurrent,
    /// No Known Space with that id exists. Create it with
    /// [`KnownSpaces::ensure_space`] first.
    UnknownSpace,
}

/// Result of a write that can only run against the current Known Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveSpaceOutcome {
    /// The write ran against the current Known Space.
    Applied,
    /// No Known Space is active, so the write did not run.
    NoActiveSpace,
}

/// Result of moving a Container between two Known Spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveOutcome {
    /// The Container left the source Known Space and joined the target.
    Moved,
    /// Nothing moved; source and target are unchanged.
    Rejected(ContainerSpaceMoveRejection),
}

/// Why [`KnownSpaces::move_container_to_space`] refused to move a Container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerSpaceMoveRejection {
    /// Source and target name the same Known Space.
    SameSpace,
    /// No Known Space with the source id exists.
    UnknownSourceSpace,
    /// No Known Space with the target id exists. Create it with
    /// [`KnownSpaces::ensure_space`] first; a move never creates one.
    UnknownTargetSpace,
    /// No Known Space holds the Container.
    NotFound,
    /// The Container belongs to a different Known Space than the one named as
    /// the source. A Container never moves across Trees on its own; the caller
    /// has to name the owner that [`KnownSpaces::container_space`] reports.
    CrossTree,
    /// The target Tree refused the subtree, for example because it already
    /// holds a Container with the same id.
    IncompatibleSubtree,
}

/// One Known Space's complete engine state.
///
/// The Tree, Floating Layer, Focus Owner, `user_floating` set and Layout Memory
/// of a Space live here and nowhere else; every mutation goes through a
/// [`KnownSpaces`] behavior operation so the five stay consistent.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaceState {
    tree: ContainerTree,
    floating_layer: FloatingLayer,
    focus_owner: FocusOwner,
    user_floating: BTreeSet<WindowId>,
    layout_memory: LayoutMemory,
}

impl KnownSpaceState {
    fn new(config: LayoutConfig) -> Self {
        Self {
            tree: ContainerTree::new(config),
            floating_layer: FloatingLayer::new(),
            focus_owner: FocusOwner::None,
            user_floating: BTreeSet::new(),
            layout_memory: LayoutMemory::default(),
        }
    }

    fn is_focus_owner_valid(&self) -> bool {
        match self.focus_owner {
            FocusOwner::Tiling(node_id) => self.tree.find_node(node_id).is_some(),
            FocusOwner::Floating(window_id) => self.floating_layer.contains(window_id),
            FocusOwner::None => false,
        }
    }

    /// The Focus Owner this Space would report: the stored owner while it still
    /// exists, then the Tree's focused node, then the Floating Layer's MRU entry.
    fn resolved_focus_owner(&self) -> FocusOwner {
        if self.is_focus_owner_valid() {
            return self.focus_owner;
        }
        self.tree
            .focused_node_id()
            .map(FocusOwner::Tiling)
            .or_else(|| self.floating_layer.entry_point().map(FocusOwner::Floating))
            .unwrap_or(FocusOwner::None)
    }

    fn restore_focus_owner(&mut self) {
        self.focus_owner = self.resolved_focus_owner();
    }

    fn synchronize_focus_from_tree(&mut self) {
        self.focus_owner = self
            .tree
            .focused_node_id()
            .map(FocusOwner::Tiling)
            .unwrap_or(FocusOwner::None);
    }

    fn recover_floating_focus(&mut self) {
        self.focus_owner = self
            .floating_layer
            .entry_point()
            .map(FocusOwner::Floating)
            .unwrap_or_else(|| {
                self.tree
                    .focused_node_id()
                    .map(FocusOwner::Tiling)
                    .unwrap_or(FocusOwner::None)
            });
    }

    /// Layout configuration is engine-level, so the Tree of every Known Space
    /// reads the same configuration. `KnownSpaces` sets it, and no caller edits
    /// `tree.config` from outside.
    fn set_config(&mut self, config: LayoutConfig) {
        self.tree.config = config;
    }

    /// Drops a window from all five per-Space facts: Tree, Floating Layer,
    /// Focus Owner, `user_floating` and Layout Memory. Focus is legalized here
    /// so no caller has to know which owner a removed window invalidates.
    fn forget_window(&mut self, window_id: WindowId) {
        let was_focused_float = self.focus_owner == FocusOwner::Floating(window_id);
        self.tree.remove(window_id);
        self.floating_layer.remove(window_id);
        self.user_floating.remove(&window_id);
        self.layout_memory.forget(window_id);
        if was_focused_float {
            self.recover_floating_focus();
        } else if !self.focus_owner.is_floating() {
            self.synchronize_focus_from_tree();
        }
    }

    fn window_ids(&self) -> Vec<WindowId> {
        let mut ids = self.tree.all_window_ids();
        ids.extend(self.floating_layer.order().iter().copied());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    fn contains_window(&self, window_id: WindowId) -> bool {
        self.tree.find_leaf(window_id).is_some() || self.floating_layer.contains(window_id)
    }

    fn container_window_ids(&self, container_id: ContainerId) -> Option<Vec<WindowId>> {
        match container_id {
            ContainerId::Tiling(node_id) => self.tree.find_node(node_id).map(|node| {
                node.all_leaves()
                    .into_iter()
                    .map(|(_, window_id)| window_id)
                    .collect()
            }),
            ContainerId::Floating(window_id) => self
                .floating_layer
                .contains(window_id)
                .then_some(vec![window_id]),
        }
    }
}

/// Read-only view of one Known Space.
///
/// A view borrows the Space for as long as it lives and never reaches its
/// mutable Tree, Floating Layer, Focus Owner or Layout Memory.
#[derive(Debug, Clone, Copy)]
pub struct KnownSpaceView<'a> {
    state: &'a KnownSpaceState,
}

impl<'a> KnownSpaceView<'a> {
    pub fn tree(&self) -> &'a ContainerTree {
        &self.state.tree
    }

    pub fn floating_layer(&self) -> &'a FloatingLayer {
        &self.state.floating_layer
    }

    /// The **raw** Focus Owner this Space stores. A floating entry that is not
    /// in the Floating Layer yet is kept: it names the window the user asked to
    /// focus. [`KnownSpaces::focus_owner_for_space`] is the legalized read.
    pub fn focus_owner(&self) -> FocusOwner {
        self.state.focus_owner
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        match self.state.focus_owner {
            FocusOwner::Tiling(node_id) => self
                .state
                .tree
                .find_node(node_id)
                .and_then(|node| node.window_id()),
            FocusOwner::Floating(window_id) => Some(window_id),
            FocusOwner::None => None,
        }
    }

    pub fn layout_memory(&self) -> &'a LayoutMemory {
        &self.state.layout_memory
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

/// The current Known Space and every known [`KnownSpaceState`].
///
/// `KnownSpaces` is the only owner of per-Space Tree, Floating Layer, Focus
/// Owner, `user_floating` and Layout Memory. Switching Spaces only changes the
/// current reference; nothing is cloned, taken or put back.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownSpaces {
    config: LayoutConfig,
    current_space: Option<SpaceId>,
    spaces: BTreeMap<SpaceId, KnownSpaceState>,
}

impl KnownSpaces {
    pub fn new(config: LayoutConfig) -> Self {
        Self {
            config,
            current_space: None,
            spaces: BTreeMap::new(),
        }
    }

    pub fn config(&self) -> &LayoutConfig {
        &self.config
    }

    /// Layout configuration is engine-level, not per-Space state: every Known
    /// Space created afterwards inherits it, and every existing Known Space
    /// adopts it, so no Space keeps a stale configuration.
    pub fn set_config(&mut self, config: LayoutConfig) {
        for state in self.spaces.values_mut() {
            state.set_config(config.clone());
        }
        self.config = config;
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.current_space
    }

    pub fn known_spaces(&self) -> Vec<SpaceId> {
        self.spaces.keys().copied().collect()
    }

    /// Creates a Known Space. This is the only operation that may create one.
    pub fn ensure_space(&mut self, space: SpaceId) -> SpaceCreationOutcome {
        if self.spaces.contains_key(&space) {
            return SpaceCreationOutcome::AlreadyKnown;
        }
        self.spaces
            .insert(space, KnownSpaceState::new(self.config.clone()));
        SpaceCreationOutcome::Created
    }

    /// Makes an existing Known Space current. It never creates one.
    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        if self.current_space == Some(space) {
            return KnownSpaceSwitchOutcome::AlreadyCurrent;
        }
        if !self.spaces.contains_key(&space) {
            return KnownSpaceSwitchOutcome::UnknownSpace;
        }
        self.current_space = Some(space);
        if let Some(state) = self.current_state_mut() {
            state.restore_focus_owner();
        }
        KnownSpaceSwitchOutcome::Switched
    }

    pub fn current_view(&self) -> Option<KnownSpaceView<'_>> {
        self.view(self.current_space?)
    }

    pub fn view(&self, space: SpaceId) -> Option<KnownSpaceView<'_>> {
        self.spaces
            .get(&space)
            .map(|state| KnownSpaceView { state })
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<&ContainerTree> {
        self.spaces.get(&space).map(|state| &state.tree)
    }

    pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer> {
        self.spaces.get(&space).map(|state| &state.floating_layer)
    }

    pub fn layout_memory_for_space(&self, space: SpaceId) -> Option<&LayoutMemory> {
        self.spaces.get(&space).map(|state| &state.layout_memory)
    }

    /// Windows that any Known Space's Layout Memory recorded as parked behind a
    /// stand-in proxy. Rescue and restore ask this instead of assuming the
    /// current Space owns every parked window.
    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.layout_memory.parked_window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.layout_memory.parks_real_window(window_id))
    }

    /// The **legalized** Focus Owner of a Known Space: the stored owner while
    /// it still exists, then the Tree's focused node, then the Floating Layer's
    /// MRU entry. Unlike [`KnownSpaces::focus_owner`] it never reports a stale
    /// owner, and it answers for any Known Space, not only the current one.
    pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner {
        self.spaces
            .get(&space)
            .map(KnownSpaceState::resolved_focus_owner)
            .unwrap_or(FocusOwner::None)
    }

    pub fn window_ids_for_space(&self, space: SpaceId) -> Vec<WindowId> {
        self.spaces
            .get(&space)
            .map(KnownSpaceState::window_ids)
            .unwrap_or_default()
    }

    pub fn contains_window_in_space(&self, space: SpaceId, window_id: WindowId) -> bool {
        self.spaces
            .get(&space)
            .is_some_and(|state| state.contains_window(window_id))
    }

    /// Every window managed by any Known Space, in either layer.
    pub fn managed_window_ids(&self) -> Vec<WindowId> {
        let mut ids = BTreeSet::new();
        for state in self.spaces.values() {
            ids.extend(state.window_ids());
        }
        ids.into_iter().collect()
    }

    pub fn contains_window(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.contains_window(window_id))
    }

    pub fn is_floating_container(&self, window_id: WindowId) -> bool {
        self.spaces
            .values()
            .any(|state| state.floating_layer.contains(window_id))
    }

    /// The Known Space that owns a Container. Floating containers are located by
    /// their window, tiling containers by their node.
    pub fn container_space(&self, container_id: ContainerId) -> Option<SpaceId> {
        let current = self.current_view();
        match container_id {
            ContainerId::Tiling(node_id) => {
                if current.is_some_and(|view| view.tree().find_node(node_id).is_some()) {
                    return self.current_space;
                }
                self.spaces.iter().find_map(|(space, state)| {
                    state.tree.find_node(node_id).is_some().then_some(*space)
                })
            }
            ContainerId::Floating(window_id) => {
                if current.is_some_and(|view| view.floating_layer().contains(window_id)) {
                    return self.current_space;
                }
                self.spaces.iter().find_map(|(space, state)| {
                    state.floating_layer.contains(window_id).then_some(*space)
                })
            }
        }
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.spaces.get(&space)?.container_window_ids(container_id)
    }

    /// The Known Space that holds a window: the Space whose Tree has it as a
    /// leaf, then the Space whose Floating Layer contains it. Callers use this
    /// single lookup instead of scanning every Tree to guess ownership.
    pub fn window_space(&self, window_id: WindowId) -> Option<SpaceId> {
        self.spaces
            .iter()
            .find_map(|(space, state)| state.tree.find_leaf(window_id).is_some().then_some(*space))
            .or_else(|| {
                self.spaces.iter().find_map(|(space, state)| {
                    state.floating_layer.contains(window_id).then_some(*space)
                })
            })
    }

    /// The current Space's **raw** Focus Owner, exactly as the command path
    /// reports it back. Unlike [`KnownSpaces::focus_owner_for_space`] it does not
    /// legalize; commands keep reporting what they just set.
    pub fn focus_owner(&self) -> FocusOwner {
        self.current_state()
            .map(|state| state.focus_owner)
            .unwrap_or(FocusOwner::None)
    }

    pub fn focused_window_id(&self) -> Option<WindowId> {
        self.current_view()
            .and_then(|view| view.focused_window_id())
    }

    /// Replaces the current Tree outright. Focus follows the replacement.
    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.tree.set_root(root);
        state.synchronize_focus_from_tree();
        ActiveSpaceOutcome::Applied
    }

    /// Moves the current Tree's focused node. The Focus Owner follows it without
    /// the caller synchronizing anything.
    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.tree.set_focused_node(node_id);
        state.synchronize_focus_from_tree();
        ActiveSpaceOutcome::Applied
    }

    pub fn retile(&mut self, window_ids: &[WindowId], screen_bounds: Rect) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        let tiled: Vec<_> = window_ids
            .iter()
            .copied()
            .filter(|window_id| !state.floating_layer.contains(*window_id))
            .collect();
        state.tree.insert_dwindle(&tiled, screen_bounds);
        state.layout_memory.clear();
        if state.focus_owner.is_floating()
            && state
                .focus_owner
                .floating_window_id()
                .is_some_and(|window_id| !state.floating_layer.contains(window_id))
        {
            state.recover_floating_focus();
        } else if !state.focus_owner.is_floating() {
            state.synchronize_focus_from_tree();
        }
        ActiveSpaceOutcome::Applied
    }

    /// Dwindle-inserts windows into the current Tree and refreshes Focus from it.
    pub fn insert_dwindle(
        &mut self,
        window_ids: &[WindowId],
        screen_bounds: Rect,
    ) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.tree.insert_dwindle(window_ids, screen_bounds);
        state.synchronize_focus_from_tree();
        ActiveSpaceOutcome::Applied
    }

    pub fn add_floating_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        if state.tree.find_leaf(window_id).is_some() {
            state.tree.remove(window_id);
        }
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        ActiveSpaceOutcome::Applied
    }

    /// Classifies one live window inside the current Known Space and keeps its
    /// Tree, Floating Layer, Focus Owner and Layout Memory consistent.
    pub fn reconcile_live_window(
        &mut self,
        live: &LiveWindow,
        screen_bounds: Rect,
    ) -> Option<WindowClass> {
        let state = self.current_state_mut()?;
        let window_id = live.id();
        let facts = WindowFacts::from(live);
        let class = if state.user_floating.contains(&window_id) {
            state.floating_layer.record_class(
                window_id,
                WindowClass::Floating,
                facts,
                live.is_resizable,
            );
            WindowClass::Floating
        } else {
            state
                .floating_layer
                .classify(window_id, facts, live.is_resizable)
        };

        let was_tree_focus = state
            .focus_owner
            .tiling_node_id()
            .is_some_and(|_| state.tree.find_leaf(window_id).is_some());
        match class {
            WindowClass::Tiled => {
                let was_floating = state.floating_layer.contains(window_id);
                let previous_tree_focus = state.tree.focused_node_id();
                state.user_floating.remove(&window_id);
                state.floating_layer.remove(window_id);
                if state.tree.find_leaf(window_id).is_none() {
                    state.tree.insert(window_id, screen_bounds);
                    state.layout_memory.forget(window_id);
                    if was_floating {
                        state.synchronize_focus_from_tree();
                    } else if let Some(previous) = previous_tree_focus
                        && state.tree.find_node(previous).is_some()
                    {
                        state.tree.set_focused_node(Some(previous));
                    } else if state.focus_owner == FocusOwner::None {
                        state.synchronize_focus_from_tree();
                    }
                }
            }
            WindowClass::Floating => {
                if state.tree.find_leaf(window_id).is_some() {
                    state.tree.remove(window_id);
                    state.layout_memory.forget(window_id);
                }
                if !state.floating_layer.contains(window_id) {
                    state.floating_layer.add(window_id);
                }
                if was_tree_focus || state.focus_owner == FocusOwner::None {
                    state.focus_owner = FocusOwner::Floating(window_id);
                }
            }
            WindowClass::Ignored => state.forget_window(window_id),
        }

        if state
            .focus_owner
            .floating_window_id()
            .is_some_and(|window_id| !state.floating_layer.contains(window_id))
        {
            state.recover_floating_focus();
        }
        Some(class)
    }

    pub fn touch_floating_recency(&mut self, window_id: WindowId) {
        if let Some(state) = self.current_state_mut()
            && state.floating_layer.contains(window_id)
        {
            state.floating_layer.touch_recency(window_id);
        }
    }

    pub fn focus_floating_window(&mut self, window_id: WindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        if !state.floating_layer.contains(window_id) {
            return false;
        }
        state.focus_owner = FocusOwner::Floating(window_id);
        state.floating_layer.touch_recency(window_id);
        true
    }

    /// Moves the focused container (or the focused window) between Tree and
    /// Floating Layer of the current Known Space.
    pub fn toggle_floating(&mut self, screen_bounds: Rect) -> Option<WindowClass> {
        let state = self.current_state_mut()?;
        if let Some(window_id) = state.focus_owner.floating_window_id() {
            if !state.floating_layer.contains(window_id) {
                state.recover_floating_focus();
                return None;
            }
            state.floating_layer.remove(window_id);
            state.user_floating.remove(&window_id);
            state.tree.insert(window_id, screen_bounds);
            state.layout_memory.forget(window_id);
            state.synchronize_focus_from_tree();
            return Some(WindowClass::Tiled);
        }

        let window_id = state
            .tree
            .focused_window_id()
            .or_else(|| state.tree.all_window_ids().first().copied())?;
        state.tree.remove(window_id);
        state.layout_memory.forget(window_id);
        state.floating_layer.add(window_id);
        state.user_floating.insert(window_id);
        state.focus_owner = FocusOwner::Floating(window_id);
        Some(WindowClass::Floating)
    }

    /// Runs one Focus command inside the current Known Space. `None` means no
    /// Known Space is active; the boolean reports whether the owner changed.
    pub fn focus_command(
        &mut self,
        command: FocusCommand,
        floating_entry: Option<WindowId>,
    ) -> Option<bool> {
        let state = self.current_state_mut()?;
        let previous = state.focus_owner;

        if let Some(current_id) = state.focus_owner.floating_window_id() {
            match command {
                FocusCommand::Floating => {
                    if let Some(window_id) =
                        floating_entry.or_else(|| state.floating_layer.entry_point())
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Tiling | FocusCommand::Parent | FocusCommand::Child => {
                    state.synchronize_focus_from_tree();
                }
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down => {
                    if let Some(direction) = command.direction()
                        && let Some(window_id) =
                            state.floating_layer.neighbour(current_id, direction)
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Next => {
                    if let Some(window_id) = state
                        .floating_layer
                        .neighbour(current_id, FocusDirection::Right)
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
                FocusCommand::Prev => {
                    if let Some(window_id) = state
                        .floating_layer
                        .neighbour(current_id, FocusDirection::Left)
                    {
                        state.focus_owner = FocusOwner::Floating(window_id);
                        state.floating_layer.touch_recency(window_id);
                    }
                }
            }
            return Some(state.focus_owner != previous);
        }

        match command {
            FocusCommand::Floating => {
                if let Some(window_id) =
                    floating_entry.or_else(|| state.floating_layer.entry_point())
                {
                    state.focus_owner = FocusOwner::Floating(window_id);
                    state.floating_layer.touch_recency(window_id);
                }
            }
            FocusCommand::Tiling => state.synchronize_focus_from_tree(),
            FocusCommand::Left | FocusCommand::Right | FocusCommand::Up | FocusCommand::Down => {
                state
                    .tree
                    .focus_direction(command.direction().expect("directional focus command"));
                state.synchronize_focus_from_tree();
            }
            FocusCommand::Parent => {
                state.tree.focus_parent();
                state.synchronize_focus_from_tree();
            }
            FocusCommand::Child => {
                state.tree.focus_child();
                state.synchronize_focus_from_tree();
            }
            FocusCommand::Next => {
                state.tree.focus_next();
                state.synchronize_focus_from_tree();
            }
            FocusCommand::Prev => {
                state.tree.focus_prev();
                state.synchronize_focus_from_tree();
            }
        }
        Some(state.focus_owner != previous)
    }

    pub fn remove_window(&mut self, window_id: WindowId) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.forget_window(window_id);
        ActiveSpaceOutcome::Applied
    }

    /// Drops a window from every Known Space except `keep`, so a window that
    /// reappears in one Space cannot linger in the others. All five facts leave
    /// the Spaces that lose the window, in the Tree and in the Floating Layer
    /// alike; user-floating intent follows it into the Space that keeps it.
    ///
    /// Reports whether any other Known Space still held the window.
    pub fn forget_window_in_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) -> bool {
        let mut was_user_floating = false;
        let mut evicted = false;
        for (space, state) in &mut self.spaces {
            if *space == keep {
                continue;
            }
            evicted |= state.contains_window(window_id);
            state.tree.remove(window_id);
            state.floating_layer.remove(window_id);
            state.layout_memory.forget(window_id);
            was_user_floating |= state.user_floating.remove(&window_id);
            state.restore_focus_owner();
        }
        if was_user_floating && let Some(state) = self.spaces.get_mut(&keep) {
            state.user_floating.insert(window_id);
        }
        evicted
    }

    /// Drops a window from one Known Space. The Tree, Floating Layer, Focus
    /// Owner, user-floating intent and Layout Memory of that Space stop naming
    /// the window; other Known Spaces are untouched.
    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.forget_window(window_id);
        true
    }

    pub fn insert_into_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        screen_bounds: Rect,
    ) -> bool {
        let is_current = self.current_space == Some(space);
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        if is_current && state.floating_layer.contains(window_id) {
            return true;
        }
        if state.tree.find_leaf(window_id).is_none() {
            state.tree.insert(window_id, screen_bounds);
        }
        if is_current {
            state.synchronize_focus_from_tree();
        }
        true
    }

    pub fn insert_floating_into_space(&mut self, space: SpaceId, window_id: WindowId) -> bool {
        let Some(state) = self.spaces.get_mut(&space) else {
            return false;
        };
        state.floating_layer.add(window_id);
        true
    }

    /// Moves a Tiling Container subtree or a Floating Container between two
    /// Known Spaces. The Container must belong to the named source Space and
    /// both Spaces are staged before anything commits, so a rejection leaves
    /// source and target untouched.
    ///
    /// The move forgets the moved windows' Layout Memory facts in both Spaces
    /// and legalizes the source's Focus Owner. `follow` makes the target the
    /// current Known Space.
    pub fn move_container_to_space(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        container_id: ContainerId,
        target_bounds: Rect,
        follow: bool,
    ) -> ContainerSpaceMoveOutcome {
        if source_space == target_space {
            return ContainerSpaceMoveOutcome::Rejected(ContainerSpaceMoveRejection::SameSpace);
        }
        if !self.spaces.contains_key(&source_space) {
            return ContainerSpaceMoveOutcome::Rejected(
                ContainerSpaceMoveRejection::UnknownSourceSpace,
            );
        }
        if !self.spaces.contains_key(&target_space) {
            return ContainerSpaceMoveOutcome::Rejected(
                ContainerSpaceMoveRejection::UnknownTargetSpace,
            );
        }
        let in_source = self
            .spaces
            .get(&source_space)
            .and_then(|state| state.container_window_ids(container_id))
            .is_some();
        if !in_source {
            let rejection = if self.container_space(container_id).is_some() {
                ContainerSpaceMoveRejection::CrossTree
            } else {
                ContainerSpaceMoveRejection::NotFound
            };
            return ContainerSpaceMoveOutcome::Rejected(rejection);
        }

        let staged = match container_id {
            ContainerId::Tiling(node_id) => self.move_tiling_container(
                source_space,
                target_space,
                node_id,
                target_bounds,
                follow,
            ),
            ContainerId::Floating(window_id) => {
                self.move_floating_container(source_space, target_space, window_id, follow)
            }
        };
        match staged {
            Ok(()) => ContainerSpaceMoveOutcome::Moved,
            Err(rejection) => ContainerSpaceMoveOutcome::Rejected(rejection),
        }
    }

    fn move_tiling_container(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        node_id: NodeId,
        target_bounds: Rect,
        follow: bool,
    ) -> Result<(), ContainerSpaceMoveRejection> {
        let Some(mut staged_source) = self.spaces.get(&source_space).cloned() else {
            return Err(ContainerSpaceMoveRejection::UnknownSourceSpace);
        };
        let Some(subtree) = staged_source.tree.find_node(node_id).cloned() else {
            return Err(ContainerSpaceMoveRejection::NotFound);
        };
        let moved_windows: Vec<WindowId> = subtree
            .all_leaves()
            .into_iter()
            .map(|(_, window_id)| window_id)
            .collect();
        let Some(mut staged_target) = self.spaces.get(&target_space).cloned() else {
            return Err(ContainerSpaceMoveRejection::UnknownTargetSpace);
        };
        if !staged_target.tree.insert_subtree(subtree, target_bounds) {
            return Err(ContainerSpaceMoveRejection::IncompatibleSubtree);
        }

        // The subtree came out of the staged source, so detaching it cannot
        // miss; both Spaces are written only once every step has succeeded.
        staged_source.tree.detach_container(node_id);
        for window_id in &moved_windows {
            staged_source.layout_memory.forget(*window_id);
        }
        staged_source.restore_focus_owner();
        staged_target.focus_owner = FocusOwner::Tiling(node_id);
        for window_id in &moved_windows {
            staged_target.layout_memory.forget(*window_id);
        }

        self.spaces.insert(source_space, staged_source);
        self.spaces.insert(target_space, staged_target);
        if follow {
            self.switch_space(target_space);
        }
        Ok(())
    }

    fn move_floating_container(
        &mut self,
        source_space: SpaceId,
        target_space: SpaceId,
        window_id: WindowId,
        follow: bool,
    ) -> Result<(), ContainerSpaceMoveRejection> {
        let Some(mut source) = self.spaces.get(&source_space).cloned() else {
            return Err(ContainerSpaceMoveRejection::UnknownSourceSpace);
        };
        if !source.floating_layer.contains(window_id) {
            return Err(ContainerSpaceMoveRejection::NotFound);
        }
        let Some(mut target) = self.spaces.get(&target_space).cloned() else {
            return Err(ContainerSpaceMoveRejection::UnknownTargetSpace);
        };

        let was_focused = source.focus_owner == FocusOwner::Floating(window_id);
        source.floating_layer.remove(window_id);
        let was_user_floating = source.user_floating.remove(&window_id);
        source.layout_memory.forget(window_id);
        if was_focused {
            source.recover_floating_focus();
        } else {
            source.restore_focus_owner();
        }

        target.floating_layer.add(window_id);
        if was_user_floating {
            target.user_floating.insert(window_id);
        }
        target.layout_memory.forget(window_id);
        target.focus_owner = FocusOwner::Floating(window_id);

        self.spaces.insert(source_space, source);
        self.spaces.insert(target_space, target);
        if follow {
            self.switch_space(target_space);
        }
        Ok(())
    }

    pub fn set_orientation(&mut self, orientation: SplitOrientation) -> Option<bool> {
        let state = self.current_state_mut()?;
        Some(state.tree.set_orientation(orientation))
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state
            .tree
            .adjust_ratio(split_id, child_index, delta, min_size, parent_rect);
        ActiveSpaceOutcome::Applied
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        let Some(state) = self.current_state_mut() else {
            return false;
        };
        state.tree.swap_windows(first, second)
    }

    /// Swaps the focused container with its nearest neighbour in a direction.
    pub fn swap_focused(&mut self, direction: FocusDirection) -> ContainerSwapOutcome {
        let (container_a, container_b) = match self.focused_swap_targets(direction) {
            Ok(targets) => targets,
            Err(rejection) => return ContainerSwapOutcome::Rejected(rejection),
        };
        self.swap_nodes(container_a, container_b)
    }

    /// Swaps the focused window's container with the nearest neighbour's window
    /// container and keeps focus on the moved window.
    pub fn swap_focused_window(&mut self, direction: FocusDirection) -> ContainerSwapOutcome {
        let (source_id, target_id) = match self.focused_window_swap_targets(direction) {
            Ok(targets) => targets,
            Err(rejection) => return ContainerSwapOutcome::Rejected(rejection),
        };
        let outcome = self.swap_nodes(source_id, target_id);
        if matches!(outcome, ContainerSwapOutcome::Swapped { .. })
            && let Some(state) = self.current_state_mut()
        {
            state.tree.set_focused_node(Some(source_id));
            state.focus_owner = FocusOwner::Tiling(source_id);
        }
        outcome
    }

    pub fn swap_containers(
        &mut self,
        container_a: ContainerId,
        container_b: ContainerId,
    ) -> ContainerSwapOutcome {
        let (ContainerId::Tiling(container_a), ContainerId::Tiling(container_b)) =
            (container_a, container_b)
        else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::UnsupportedContainer);
        };
        self.swap_nodes(container_a, container_b)
    }

    fn focused_swap_targets(
        &self,
        direction: FocusDirection,
    ) -> Result<(NodeId, NodeId), ContainerSwapRejection> {
        let Some(state) = self.current_state() else {
            return Err(ContainerSwapRejection::NoFocusedContainer);
        };
        match state.focus_owner {
            FocusOwner::Floating(_) => Err(ContainerSwapRejection::UnsupportedContainer),
            FocusOwner::None => Err(ContainerSwapRejection::NoFocusedContainer),
            FocusOwner::Tiling(focused_id) => {
                let focused = state
                    .tree
                    .find_node(focused_id)
                    .ok_or(ContainerSwapRejection::NotFound)?;
                let target = state
                    .tree
                    .get_tree_next(focused, direction)
                    .ok_or(ContainerSwapRejection::NoNeighbour)?;
                Ok((focused_id, target.id()))
            }
        }
    }

    fn focused_window_swap_targets(
        &self,
        direction: FocusDirection,
    ) -> Result<(NodeId, NodeId), ContainerSwapRejection> {
        let Some(state) = self.current_state() else {
            return Err(ContainerSwapRejection::NoFocusedContainer);
        };
        match state.focus_owner {
            FocusOwner::Floating(_) => Err(ContainerSwapRejection::UnsupportedContainer),
            FocusOwner::None => Err(ContainerSwapRejection::NoFocusedContainer),
            FocusOwner::Tiling(focused_id) => {
                let focused = state
                    .tree
                    .find_node(focused_id)
                    .ok_or(ContainerSwapRejection::NotFound)?;
                let source_id = state.tree.descend_focused(focused);
                let source = state
                    .tree
                    .find_node(source_id)
                    .ok_or(ContainerSwapRejection::NotFound)?;
                let target = state
                    .tree
                    .get_tree_next(source, direction)
                    .ok_or(ContainerSwapRejection::NoNeighbour)?;
                Ok((source_id, state.tree.descend_focused(target)))
            }
        }
    }

    fn swap_nodes(&mut self, container_a: NodeId, container_b: NodeId) -> ContainerSwapOutcome {
        if container_a == container_b {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::SameContainer);
        }
        let Some(space_a) = self.container_space(ContainerId::Tiling(container_a)) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(space_b) = self.container_space(ContainerId::Tiling(container_b)) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        if space_a != space_b || Some(space_a) != self.current_space {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::CrossTree);
        }
        let Some(state) = self.current_state_mut() else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(node_a) = state.tree.find_node(container_a) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        let Some(node_b) = state.tree.find_node(container_b) else {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::NotFound);
        };
        if node_a.find_node(container_b).is_some() || node_b.find_node(container_a).is_some() {
            return ContainerSwapOutcome::Rejected(ContainerSwapRejection::OverlappingSubtrees);
        }
        if state.tree.swap_containers(container_a, container_b) {
            return ContainerSwapOutcome::Swapped {
                container_a,
                container_b,
            };
        }
        ContainerSwapOutcome::Rejected(ContainerSwapRejection::OverlappingSubtrees)
    }

    /// Runs one layout pass for the current Known Space and records its facts in
    /// that Space's Layout Memory.
    pub fn apply_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let Some(state) = self.current_state_mut() else {
            return LayoutPassReport::default();
        };
        crate::apply_layout(
            &state.tree,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    /// Runs one interactive layout pass for the current Known Space.
    pub fn apply_interactive_layout(
        &mut self,
        screen_bounds: Rect,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        let Some(state) = self.current_state_mut() else {
            return LayoutPassReport::default();
        };
        crate::apply_interactive_layout(
            &state.tree,
            screen_bounds,
            writer,
            diagnostics,
            standins,
            &mut state.layout_memory,
        )
    }

    pub fn clear_current_layout_memory(&mut self) -> ActiveSpaceOutcome {
        let Some(state) = self.current_state_mut() else {
            return ActiveSpaceOutcome::NoActiveSpace;
        };
        state.layout_memory.clear();
        ActiveSpaceOutcome::Applied
    }

    /// Layout Memory is per Known Space, but disabling tiling drops every
    /// Space's recorded layout facts, as the global switch always did.
    pub fn clear_all_layout_memory(&mut self) {
        for state in self.spaces.values_mut() {
            state.layout_memory.clear();
        }
    }

    fn current_state(&self) -> Option<&KnownSpaceState> {
        self.spaces.get(&self.current_space?)
    }

    fn current_state_mut(&mut self) -> Option<&mut KnownSpaceState> {
        let space = self.current_space?;
        self.spaces.get_mut(&space)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveSpaceOutcome, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
        KnownSpaceSwitchOutcome, KnownSpaceView, KnownSpaces, SpaceCreationOutcome,
    };
    use crate::{
        ContainerNode, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, FocusCommand,
        FocusOwner, LayoutConfig, LiveWindow, NodeId, Point, ReadError, Rect, SpaceId,
        SplitOrientation, StandIn, StandInContent, StandInPresenter, Window, WindowClass,
        WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading, WindowWriteError,
        WindowWriting,
    };
    use std::collections::BTreeSet;

    fn bounds() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 800.0)
    }

    fn two_leaf_split(ratios: [f64; 2]) -> ContainerNode {
        ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::leaf(NodeId(1), WindowId(1)),
                ContainerNode::leaf(NodeId(2), WindowId(2)),
            ],
            Some(ratios.to_vec()),
        )
    }

    /// A world where Known Space #1 owns a tree with preserved ratios, two
    /// floating windows in a known order and MRU, a floating Focus Owner and
    /// user-floating intent; Known Space #2 owns a single tiled window.
    fn two_space_world() -> KnownSpaces {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        assert_eq!(
            spaces.ensure_space(SpaceId(1)),
            SpaceCreationOutcome::Created
        );
        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::Switched
        );
        spaces.set_tree_root(Some(two_leaf_split([0.3, 0.7])));
        spaces.add_floating_window(WindowId(70));
        spaces.add_floating_window(WindowId(71));
        assert!(spaces.focus_floating_window(WindowId(70)));

        assert_eq!(
            spaces.ensure_space(SpaceId(2)),
            SpaceCreationOutcome::Created
        );
        assert_eq!(
            spaces.switch_space(SpaceId(2)),
            KnownSpaceSwitchOutcome::Switched
        );
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces
    }

    /// A two-level Tree: `NodeId(3)` splits a nested `NodeId(4)` split (windows
    /// 1 and 2 with their own ratios) from a leaf (window 5).
    fn nested_split() -> ContainerNode {
        ContainerNode::split(
            NodeId(3),
            SplitOrientation::Horizontal,
            vec![
                ContainerNode::split(
                    NodeId(4),
                    SplitOrientation::Horizontal,
                    vec![
                        ContainerNode::leaf(NodeId(1), WindowId(1)),
                        ContainerNode::leaf(NodeId(2), WindowId(2)),
                    ],
                    Some(vec![0.3, 0.7]),
                ),
                ContainerNode::leaf(NodeId(5), WindowId(5)),
            ],
            Some(vec![0.4, 0.6]),
        )
    }

    /// A world for Container migration: Known Space #1 tiles a nested split
    /// whose `NodeId(4)` subtree holds windows 1 and 2, Known Space #2 tiles a
    /// single window, and both Spaces have been laid out. The current Space is
    /// #1 with the moved subtree focused.
    fn tiling_migration_world() -> KnownSpaces {
        let mut desktop = FixedDesktop::default();
        for window_id in [1, 2, 5, 9] {
            desktop.record(WindowId(window_id));
        }
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(nested_split()));
        spaces.set_focused_node(Some(NodeId(4)));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.switch_space(SpaceId(1));
        spaces
    }

    fn assert_first_space_is_intact(space: KnownSpaceView<'_>) {
        assert_eq!(
            space.tree().all_window_ids(),
            vec![WindowId(1), WindowId(2)],
            "switching must preserve the Tree"
        );
        assert_eq!(
            space
                .tree()
                .find_node(NodeId(3))
                .expect("the split survives the switch")
                .ratios(),
            &[0.3, 0.7],
            "switching must preserve Tree ratios"
        );
        assert_eq!(
            space.floating_layer().order(),
            &[WindowId(70), WindowId(71)],
            "switching must preserve Floating Layer order"
        );
        assert_eq!(
            space.floating_layer().recency(),
            &[WindowId(70), WindowId(71)],
            "switching must preserve Floating Layer MRU"
        );
        assert_eq!(space.focus_owner(), FocusOwner::Floating(WindowId(70)));
        assert_eq!(
            space.user_floating(),
            &BTreeSet::from([WindowId(70), WindowId(71)]),
            "switching must preserve user-floating intent"
        );
        assert!(
            space
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some()
                && space
                    .layout_memory()
                    .interaction_rect(WindowId(2))
                    .is_some(),
            "switching must preserve the Space's own layout facts"
        );
        assert!(
            space
                .layout_memory()
                .interaction_rect(WindowId(9))
                .is_none(),
            "a Known Space must not inherit another Space's layout facts"
        );
    }

    fn assert_second_space_is_intact(space: KnownSpaceView<'_>) {
        assert_eq!(
            space.tree().all_window_ids(),
            vec![WindowId(9)],
            "switching must preserve the Tree"
        );
        assert_eq!(
            space
                .tree()
                .find_node(NodeId(9))
                .expect("the leaf survives the switch")
                .ratios(),
            &[],
            "a single-leaf Tree has no ratios"
        );
        assert!(
            space.floating_layer().is_empty(),
            "an empty Floating Layer stays empty"
        );
        assert_eq!(space.focus_owner(), FocusOwner::Tiling(NodeId(9)));
        assert!(
            space.user_floating().is_empty(),
            "user-floating intent belongs to the Space that recorded it"
        );
        assert!(
            space
                .layout_memory()
                .interaction_rect(WindowId(9))
                .is_some(),
            "switching must preserve the Space's own layout facts"
        );
        assert!(
            space
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none(),
            "a Known Space must not inherit another Space's layout facts"
        );
    }

    #[test]
    fn no_known_space_is_active_until_ensure_space_creates_one() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        assert_eq!(spaces.current_space(), None);
        assert!(spaces.known_spaces().is_empty());
        assert!(spaces.current_view().is_none());
        assert!(spaces.view(SpaceId(1)).is_none());

        assert_eq!(
            spaces.ensure_space(SpaceId(1)),
            SpaceCreationOutcome::Created
        );
        assert_eq!(spaces.current_space(), None, "creating is not switching");
        assert_eq!(spaces.known_spaces(), vec![SpaceId(1)]);
        let space = spaces.view(SpaceId(1)).expect("known space has a view");
        assert!(space.tree().root().is_none());
        assert!(space.floating_layer().is_empty());
        assert_eq!(space.focus_owner(), FocusOwner::None);
        assert!(space.user_floating().is_empty());
        assert!(space.layout_memory().parked_window_ids().is_empty());

        assert_eq!(
            spaces.ensure_space(SpaceId(1)),
            SpaceCreationOutcome::AlreadyKnown
        );
        assert_eq!(spaces.known_spaces(), vec![SpaceId(1)]);
    }

    #[test]
    fn switching_to_an_unknown_space_does_not_create_it() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::AlreadyCurrent
        );

        assert_eq!(
            spaces.switch_space(SpaceId(2)),
            KnownSpaceSwitchOutcome::UnknownSpace
        );
        assert_eq!(spaces.current_space(), Some(SpaceId(1)));
        assert_eq!(spaces.known_spaces(), vec![SpaceId(1)]);
        assert!(spaces.view(SpaceId(2)).is_none());
    }

    #[test]
    fn a_layout_config_change_reaches_every_known_space() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.ensure_space(SpaceId(2));

        let wider_gap = LayoutConfig {
            gap: 42.0,
            ..LayoutConfig::default()
        };
        spaces.set_config(wider_gap.clone());

        assert_eq!(spaces.config(), &wider_gap);
        for space in [SpaceId(1), SpaceId(2)] {
            assert_eq!(
                spaces
                    .view(space)
                    .expect("both Spaces stay known")
                    .tree()
                    .config,
                wider_gap,
                "layout configuration is engine-level: every Known Space reads it"
            );
        }
    }

    #[test]
    fn writes_that_need_an_active_space_report_no_active_space() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        assert_eq!(
            spaces.retile(&[WindowId(1)], bounds()),
            ActiveSpaceOutcome::NoActiveSpace
        );
        assert_eq!(
            spaces.add_floating_window(WindowId(1)),
            ActiveSpaceOutcome::NoActiveSpace
        );
        assert_eq!(
            spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(1), WindowId(1)))),
            ActiveSpaceOutcome::NoActiveSpace
        );
        assert_eq!(
            spaces.set_focused_node(Some(NodeId(1))),
            ActiveSpaceOutcome::NoActiveSpace
        );
        assert_eq!(
            spaces.remove_window(WindowId(1)),
            ActiveSpaceOutcome::NoActiveSpace
        );
        assert_eq!(spaces.toggle_floating(bounds()), None);
        assert_eq!(
            spaces.focus_command(FocusCommand::Right, None),
            None,
            "focus commands cannot invent a Known Space"
        );
        assert!(
            spaces
                .reconcile_live_window(&live_window(WindowId(1)), bounds())
                .is_none()
        );
        assert_eq!(spaces.set_orientation(SplitOrientation::Vertical), None);

        let desktop = FixedDesktop::default();
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;
        assert_eq!(
            spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins),
            crate::LayoutPassReport::default(),
            "a layout pass without an active Known Space does not run"
        );
        assert_eq!(
            spaces.apply_interactive_layout(bounds(), &writer, &diagnostics, &mut standins),
            crate::LayoutPassReport::default()
        );
        assert!(spaces.known_spaces().is_empty());
    }

    #[test]
    fn member_operations_on_an_unknown_space_do_not_create_it() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.5, 0.5])));

        assert!(!spaces.insert_into_space(SpaceId(2), WindowId(20), bounds()));
        assert!(!spaces.insert_floating_into_space(SpaceId(2), WindowId(20)));
        assert!(!spaces.remove_from_space(SpaceId(2), WindowId(20)));
        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(3)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Rejected(ContainerSpaceMoveRejection::UnknownTargetSpace),
            "an unknown target Known Space is refused, not created on demand"
        );
        assert_eq!(
            spaces.container_window_ids(SpaceId(2), crate::ContainerId::tiling(NodeId(3))),
            None
        );
        assert!(spaces.window_ids_for_space(SpaceId(2)).is_empty());
        assert_eq!(spaces.focus_owner_for_space(SpaceId(2)), FocusOwner::None);
        assert!(spaces.view(SpaceId(2)).is_none());

        assert_eq!(
            spaces.known_spaces(),
            vec![SpaceId(1)],
            "only ensure_space may add a Known Space"
        );
        assert_eq!(
            spaces
                .current_view()
                .expect("space 1 is current")
                .tree()
                .all_window_ids(),
            vec![WindowId(1), WindowId(2)],
            "a refused member operation leaves the Known Space untouched"
        );
    }

    #[test]
    fn switching_between_two_known_spaces_preserves_all_five_facts() {
        let mut desktop = FixedDesktop::default();
        desktop.record(WindowId(1));
        desktop.record(WindowId(2));
        desktop.record(WindowId(9));
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.3, 0.7])));
        spaces.add_floating_window(WindowId(70));
        spaces.add_floating_window(WindowId(71));
        assert!(spaces.focus_floating_window(WindowId(70)));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        assert_first_space_is_intact(spaces.view(SpaceId(1)).expect("space 1 is known"));
        assert_second_space_is_intact(spaces.current_view().expect("space 2 is current"));

        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_first_space_is_intact(spaces.current_view().expect("space 1 is current"));
        assert_second_space_is_intact(spaces.view(SpaceId(2)).expect("space 2 is known"));

        assert_eq!(
            spaces.switch_space(SpaceId(2)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_second_space_is_intact(spaces.current_view().expect("space 2 is current"));
        assert_first_space_is_intact(spaces.view(SpaceId(1)).expect("space 1 is known"));

        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_first_space_is_intact(spaces.current_view().expect("space 1 is current"));
    }

    #[test]
    fn switching_spaces_restores_tree_ratios_floating_layer_focus_and_user_floating() {
        let mut spaces = two_space_world();

        assert_eq!(spaces.current_space(), Some(SpaceId(2)));
        let second = spaces.current_view().expect("space 2 is current");
        assert_eq!(second.tree().all_window_ids(), vec![WindowId(9)]);
        assert!(second.floating_layer().is_empty());

        assert_eq!(
            spaces.switch_space(SpaceId(1)),
            KnownSpaceSwitchOutcome::Switched
        );
        let first = spaces.current_view().expect("space 1 is current");
        assert_eq!(
            first.tree().find_node(NodeId(3)).unwrap().ratios(),
            &[0.3, 0.7]
        );
        assert_eq!(
            first.floating_layer().order(),
            &[WindowId(70), WindowId(71)]
        );
        assert_eq!(
            first.floating_layer().recency(),
            &[WindowId(70), WindowId(71)]
        );
        assert_eq!(first.focus_owner(), FocusOwner::Floating(WindowId(70)));
        assert!(first.user_floating().contains(&WindowId(70)));
        assert!(first.user_floating().contains(&WindowId(71)));

        assert_eq!(
            spaces.switch_space(SpaceId(2)),
            KnownSpaceSwitchOutcome::Switched
        );
        assert_eq!(
            spaces.current_view().unwrap().tree().all_window_ids(),
            vec![WindowId(9)]
        );
    }

    #[test]
    fn focus_owner_is_legalized_inside_the_space_that_owns_it() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.5, 0.5])));
        spaces.set_focused_node(Some(NodeId(2)));
        assert_eq!(
            spaces.current_view().unwrap().focus_owner(),
            FocusOwner::Tiling(NodeId(2))
        );

        spaces.remove_window(WindowId(2));
        assert_eq!(
            spaces.current_view().unwrap().focus_owner(),
            FocusOwner::Tiling(NodeId(1)),
            "a removed tiling window hands focus to the surviving Tree"
        );

        spaces.add_floating_window(WindowId(80));
        spaces.add_floating_window(WindowId(81));
        assert!(spaces.focus_floating_window(WindowId(81)));
        spaces.remove_window(WindowId(81));
        assert_eq!(
            spaces.current_view().unwrap().focus_owner(),
            FocusOwner::Floating(WindowId(80)),
            "a removed floating window hands focus to the Floating Layer MRU entry"
        );
    }

    #[test]
    fn layout_memory_belongs_to_the_space_that_was_laid_out() {
        let mut desktop = FixedDesktop::default();
        desktop.record(WindowId(1));
        desktop.record(WindowId(2));
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.5, 0.5])));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);
        assert!(
            spaces
                .current_view()
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some()
        );

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        assert!(
            spaces
                .current_view()
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none(),
            "another Known Space must not inherit layout facts"
        );
        spaces.retile(&[], bounds());
        spaces.switch_space(SpaceId(1));
        assert!(
            spaces
                .current_view()
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some(),
            "retiling one Known Space must not clear another one's layout facts"
        );
    }

    #[test]
    fn container_ids_locate_the_known_space_that_owns_them() {
        let spaces = two_space_world();
        assert_eq!(
            spaces.container_space(crate::ContainerId::tiling(NodeId(3))),
            Some(SpaceId(1))
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::floating(WindowId(71))),
            Some(SpaceId(1))
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::tiling(NodeId(9))),
            Some(SpaceId(2))
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::tiling(NodeId(404))),
            None
        );
    }

    #[test]
    fn tiling_container_migration_carries_the_whole_subtree_between_known_spaces() {
        let mut spaces = tiling_migration_world();

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(4)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Moved
        );

        let target = spaces.view(SpaceId(2)).expect("space 2 is known");
        assert_eq!(
            target.tree().all_window_ids(),
            vec![WindowId(9), WindowId(1), WindowId(2)],
            "the whole subtree joins the target Tree"
        );
        assert_eq!(
            target
                .tree()
                .find_node(NodeId(4))
                .expect("the moved ContainerID survives")
                .ratios(),
            &[0.3, 0.7],
            "the moved subtree keeps its own ratios"
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::tiling(NodeId(4))),
            Some(SpaceId(2)),
            "the ContainerID locates its new Known Space"
        );
        assert_eq!(
            target.focus_owner(),
            FocusOwner::Tiling(NodeId(4)),
            "the moved Container becomes the target's Focus Owner"
        );

        let source = spaces.view(SpaceId(1)).expect("space 1 is known");
        assert_eq!(
            source.tree().all_window_ids(),
            vec![WindowId(5)],
            "the source keeps only the containers that stayed"
        );
        assert_eq!(
            source.focus_owner(),
            FocusOwner::Tiling(NodeId(5)),
            "the source's Focus Owner recovers to the container that stayed"
        );
        assert_eq!(
            spaces.current_space(),
            Some(SpaceId(1)),
            "a move without follow does not switch Known Spaces"
        );

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(2),
                SpaceId(1),
                crate::ContainerId::tiling(NodeId(4)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Moved,
            "migration works in both directions"
        );

        let source = spaces.view(SpaceId(1)).expect("space 1 is known");
        let mut returned_windows = source.tree().all_window_ids();
        returned_windows.sort_unstable();
        assert_eq!(
            returned_windows,
            vec![WindowId(1), WindowId(2), WindowId(5)]
        );
        assert_eq!(
            source
                .tree()
                .find_node(NodeId(4))
                .expect("the subtree returns with its ContainerID")
                .ratios(),
            &[0.3, 0.7]
        );
        assert_eq!(source.focus_owner(), FocusOwner::Tiling(NodeId(4)));
        assert_eq!(
            spaces
                .view(SpaceId(2))
                .expect("space 2 is known")
                .tree()
                .all_window_ids(),
            vec![WindowId(9)],
            "the target keeps only its own window after the reverse move"
        );
    }

    #[test]
    fn floating_container_migration_keeps_identity_order_and_focus_memory() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces.add_floating_window(WindowId(70));
        spaces.add_floating_window(WindowId(71));
        assert!(spaces.focus_floating_window(WindowId(71)));

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(8), WindowId(8))));
        spaces.add_floating_window(WindowId(80));
        spaces.switch_space(SpaceId(1));

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::floating(WindowId(71)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Moved
        );

        let source = spaces.view(SpaceId(1)).expect("space 1 is known");
        assert_eq!(
            source.floating_layer().order(),
            &[WindowId(70)],
            "the moved container leaves the source layer"
        );
        assert_eq!(
            source.focus_owner(),
            FocusOwner::Floating(WindowId(70)),
            "the source's focus recovers to its Floating Layer MRU entry"
        );
        assert_eq!(
            source.user_floating(),
            &BTreeSet::from([WindowId(70)]),
            "user-floating intent stays with the Space that keeps the window"
        );

        let target = spaces.view(SpaceId(2)).expect("space 2 is known");
        assert_eq!(
            target.floating_layer().order(),
            &[WindowId(80), WindowId(71)],
            "the moved container arrives on top while existing order is preserved"
        );
        assert_eq!(
            target.floating_layer().recency(),
            &[WindowId(71), WindowId(80)],
            "the moved container becomes the target's most recent entry"
        );
        assert_eq!(target.focus_owner(), FocusOwner::Floating(WindowId(71)));
        assert!(
            target.user_floating().contains(&WindowId(71)),
            "the window keeps its floating classification in the target"
        );
        assert!(
            target.tree().find_leaf(WindowId(71)).is_none(),
            "a floating container never lands in the target Tree"
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::floating(WindowId(71))),
            Some(SpaceId(2)),
            "the ContainerID locates its new Known Space"
        );

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(2),
                SpaceId(1),
                crate::ContainerId::floating(WindowId(71)),
                bounds(),
                true,
            ),
            ContainerSpaceMoveOutcome::Moved,
            "migration works in both directions"
        );
        assert_eq!(
            spaces.current_space(),
            Some(SpaceId(1)),
            "follow moves the current Known Space to the target"
        );
        let source = spaces.current_view().expect("space 1 is current");
        assert_eq!(
            source.floating_layer().order(),
            &[WindowId(70), WindowId(71)]
        );
        assert_eq!(source.focus_owner(), FocusOwner::Floating(WindowId(71)));
        assert!(
            source.user_floating().contains(&WindowId(71)),
            "user-floating intent follows the container back"
        );
        assert_eq!(
            spaces
                .view(SpaceId(2))
                .expect("space 2 is known")
                .floating_layer()
                .order(),
            &[WindowId(80)]
        );
    }

    #[test]
    fn rejected_container_migration_leaves_both_known_spaces_untouched() {
        let mut spaces = tiling_migration_world();
        let untouched = spaces.clone();

        let rejections = [
            (
                SpaceId(1),
                SpaceId(1),
                crate::ContainerId::tiling(NodeId(4)),
                ContainerSpaceMoveRejection::SameSpace,
            ),
            (
                SpaceId(7),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(4)),
                ContainerSpaceMoveRejection::UnknownSourceSpace,
            ),
            (
                SpaceId(1),
                SpaceId(7),
                crate::ContainerId::tiling(NodeId(4)),
                ContainerSpaceMoveRejection::UnknownTargetSpace,
            ),
            (
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(404)),
                ContainerSpaceMoveRejection::NotFound,
            ),
            (
                SpaceId(2),
                SpaceId(1),
                crate::ContainerId::tiling(NodeId(4)),
                ContainerSpaceMoveRejection::CrossTree,
            ),
            (
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::floating(WindowId(404)),
                ContainerSpaceMoveRejection::NotFound,
            ),
        ];
        for (source, target, container_id, rejection) in rejections {
            assert_eq!(
                spaces.move_container_to_space(source, target, container_id, bounds(), false),
                ContainerSpaceMoveOutcome::Rejected(rejection),
                "{container_id} from {source:?} to {target:?}"
            );
            assert_eq!(
                spaces, untouched,
                "a rejected migration must not touch source or target"
            );
        }

        assert_eq!(
            spaces.known_spaces(),
            vec![SpaceId(1), SpaceId(2)],
            "a rejected migration never creates the named Known Space"
        );
        assert_eq!(
            spaces.container_space(crate::ContainerId::tiling(NodeId(4))),
            Some(SpaceId(1)),
            "the rejected Container stays where it was"
        );
    }

    #[test]
    fn a_target_tree_that_refuses_the_subtree_rejects_the_migration() {
        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(4), WindowId(1))));
        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(4), WindowId(9))));
        spaces.switch_space(SpaceId(1));
        let untouched = spaces.clone();

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(4)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Rejected(ContainerSpaceMoveRejection::IncompatibleSubtree),
            "a target Tree that already holds the ContainerID cannot take the subtree"
        );
        assert_eq!(spaces, untouched);
    }

    #[test]
    fn moving_a_container_forgets_its_layout_facts_in_both_known_spaces() {
        let mut desktop = FixedDesktop::default();
        for window_id in [1, 2, 9] {
            desktop.record(WindowId(window_id));
        }
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.5, 0.5])));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        // Window 1 was laid out in Space #2 during an earlier transient
        // membership, so the target holds a fact for it that this migration
        // makes stale.
        assert!(spaces.insert_into_space(SpaceId(2), WindowId(1), bounds()));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);
        assert!(
            spaces
                .view(SpaceId(2))
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some()
        );
        spaces.switch_space(SpaceId(1));

        assert_eq!(
            spaces.move_container_to_space(
                SpaceId(1),
                SpaceId(2),
                crate::ContainerId::tiling(NodeId(1)),
                bounds(),
                false,
            ),
            ContainerSpaceMoveOutcome::Moved
        );

        let source = spaces.view(SpaceId(1)).expect("space 1 is known");
        assert!(
            source
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none(),
            "the moved window's fact is forgotten in the source"
        );
        assert!(
            source
                .layout_memory()
                .interaction_rect(WindowId(2))
                .is_some(),
            "a window that stayed keeps its fact in the source"
        );

        let target = spaces.view(SpaceId(2)).expect("space 2 is known");
        assert!(
            target
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none(),
            "the moved window's stale fact is forgotten in the target"
        );
        assert!(
            target
                .layout_memory()
                .interaction_rect(WindowId(9))
                .is_some(),
            "an untouched window keeps its fact in the target"
        );
    }

    #[test]
    fn window_lookups_identify_the_known_space_that_owns_a_window() {
        let spaces = two_space_world();

        assert_eq!(
            spaces.window_space(WindowId(1)),
            Some(SpaceId(1)),
            "a tiled window belongs to the Space whose Tree holds it"
        );
        assert_eq!(
            spaces.window_space(WindowId(70)),
            Some(SpaceId(1)),
            "a floating window belongs to the Space whose Floating Layer holds it"
        );
        assert_eq!(spaces.window_space(WindowId(9)), Some(SpaceId(2)));
        assert_eq!(spaces.window_space(WindowId(404)), None);
    }

    /// Known Space #1 tiles windows 1 and 2, floats window 70 with user-floating
    /// intent and the Floating focus; Known Space #2 tiles window 9.
    /// Both Spaces have been laid out, so both own Layout Memory facts.
    fn two_laid_out_spaces_world() -> KnownSpaces {
        let mut desktop = FixedDesktop::default();
        for window_id in [1, 2, 9, 70] {
            desktop.record(WindowId(window_id));
        }
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(two_leaf_split([0.5, 0.5])));
        spaces.add_floating_window(WindowId(70));
        spaces.focus_floating_window(WindowId(70));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.switch_space(SpaceId(1));
        spaces
    }

    #[test]
    fn a_window_that_leaves_other_known_spaces_takes_its_user_floating_intent_with_it() {
        let mut spaces = two_laid_out_spaces_world();
        assert_eq!(
            spaces.view(SpaceId(1)).unwrap().focus_owner(),
            FocusOwner::Floating(WindowId(70))
        );

        spaces.forget_window_in_other_spaces(WindowId(70), SpaceId(2));

        let first = spaces.view(SpaceId(1)).unwrap();
        assert!(
            !first.floating_layer().contains(WindowId(70)),
            "the window leaves the Floating Layer of the Space that lost it"
        );
        assert!(
            first.user_floating().is_empty(),
            "the window leaves the user-floating intent of the Space that lost it"
        );
        assert_ne!(
            first.focus_owner(),
            FocusOwner::Floating(WindowId(70)),
            "the Focus Owner of the Space that lost the window is legalized"
        );
        assert_eq!(
            spaces.view(SpaceId(2)).unwrap().user_floating(),
            &BTreeSet::from([WindowId(70)]),
            "the user-floating intent follows the window into the Space that keeps it"
        );
    }

    #[test]
    fn a_window_that_leaves_other_known_spaces_takes_its_layout_facts_with_it() {
        let mut spaces = two_laid_out_spaces_world();
        assert!(
            spaces
                .view(SpaceId(1))
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some()
        );

        spaces.forget_window_in_other_spaces(WindowId(1), SpaceId(2));

        let first = spaces.view(SpaceId(1)).unwrap();
        assert_eq!(
            first.tree().all_window_ids(),
            vec![WindowId(2)],
            "the window leaves the Tree of the Space that lost it"
        );
        assert!(
            first
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none(),
            "the window leaves the Layout Memory of the Space that lost it"
        );
        assert!(
            first
                .layout_memory()
                .interaction_rect(WindowId(2))
                .is_some(),
            "a window that stayed keeps its layout fact"
        );
        assert_ne!(
            first.focus_owner(),
            FocusOwner::Tiling(NodeId(1)),
            "the Focus Owner no longer names the container that left"
        );
        assert!(
            spaces
                .view(SpaceId(2))
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(9))
                .is_some(),
            "the Space that keeps the window is untouched"
        );
    }

    #[test]
    fn removing_a_window_from_one_known_space_clears_all_five_facts_there() {
        let mut spaces = two_laid_out_spaces_world();

        assert!(spaces.remove_from_space(SpaceId(1), WindowId(70)));

        let first = spaces.view(SpaceId(1)).unwrap();
        assert!(!first.floating_layer().contains(WindowId(70)));
        assert!(
            first.user_floating().is_empty(),
            "a removed window must not keep user-floating intent"
        );
        assert_ne!(first.focus_owner(), FocusOwner::Floating(WindowId(70)));
        assert!(
            first
                .layout_memory()
                .interaction_rect(WindowId(70))
                .is_none()
        );
        assert!(
            spaces.view(SpaceId(2)).unwrap().user_floating().is_empty(),
            "removing a window from one Space moves no intent into another"
        );

        assert!(spaces.remove_from_space(SpaceId(1), WindowId(1)));
        let first = spaces.view(SpaceId(1)).unwrap();
        assert_eq!(first.tree().all_window_ids(), vec![WindowId(2)]);
        assert!(
            first
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_none()
        );
    }

    #[test]
    fn an_ignored_window_leaves_no_layout_fact_behind() {
        let mut desktop = FixedDesktop::default();
        desktop.record(WindowId(1));
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(1), WindowId(1))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);
        assert!(
            spaces
                .current_view()
                .unwrap()
                .layout_memory()
                .interaction_rect(WindowId(1))
                .is_some()
        );

        let mut gone = live_window(WindowId(1));
        gone.window.is_on_screen = false;
        assert_eq!(
            spaces.reconcile_live_window(&gone, bounds()),
            Some(WindowClass::Ignored)
        );

        let view = spaces.view(SpaceId(1)).unwrap();
        assert!(view.tree().all_window_ids().is_empty());
        assert!(!view.floating_layer().contains(WindowId(1)));
        assert!(view.user_floating().is_empty());
        assert!(
            view.layout_memory().interaction_rect(WindowId(1)).is_none(),
            "a window that is no longer managed leaves no layout fact"
        );
    }

    #[test]
    fn parked_windows_are_reported_across_every_known_space() {
        let mut desktop = FixedDesktop::default();
        desktop.record_parked(WindowId(1));
        desktop.record_parked(WindowId(9));
        let writer = NullWriter;
        let diagnostics = NullDiagnostics;
        let mut standins = NullStandIns;

        let mut spaces = KnownSpaces::new(LayoutConfig::default());
        spaces.ensure_space(SpaceId(1));
        spaces.switch_space(SpaceId(1));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(1), WindowId(1))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        spaces.ensure_space(SpaceId(2));
        spaces.switch_space(SpaceId(2));
        spaces.set_tree_root(Some(ContainerNode::leaf(NodeId(9), WindowId(9))));
        spaces.apply_layout(bounds(), &desktop, &writer, &diagnostics, &mut standins);

        assert!(
            spaces
                .current_view()
                .unwrap()
                .layout_memory()
                .parks_real_window(WindowId(9)),
            "the current Space parks its own window"
        );
        assert!(
            spaces.parks_real_window(WindowId(1)),
            "a window parked behind another Known Space is still this engine's own"
        );
        assert_eq!(
            spaces.parked_window_ids(),
            vec![WindowId(1), WindowId(9)],
            "every Known Space's parked windows are reported together"
        );
        assert!(!spaces.parks_real_window(WindowId(2)));
    }

    fn live_window(window_id: WindowId) -> LiveWindow {
        LiveWindow {
            window: Window {
                id: window_id,
                pid: crate::ProcessId(999),
                app_name: Some("Synthetic".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
            },
            frame: Some(Rect::new(20.0, 20.0, 400.0, 300.0)),
            title: Some("Synthetic".into()),
            subrole: Some(concat!("AX", "StandardWindow").into()),
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    #[derive(Default)]
    struct FixedDesktop {
        live: Vec<LiveWindow>,
        limits: std::collections::BTreeMap<WindowId, WindowLimits>,
    }

    impl FixedDesktop {
        fn record(&mut self, window_id: WindowId) {
            self.live.push(live_window(window_id));
        }

        /// A window whose minimum size exceeds the test screen, so the layout
        /// has to park it behind a stand-in proxy instead of placing it.
        fn record_parked(&mut self, window_id: WindowId) {
            self.record(window_id);
            self.limits.insert(
                window_id,
                WindowLimits {
                    min_width: Some(2_000.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            );
        }
    }

    impl WindowReading for FixedDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&crate::DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(Vec::new())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            Ok(self
                .live
                .iter()
                .find(|live| live.id() == window_id)
                .cloned())
        }

        fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(self
                .limits
                .get(&window_id)
                .copied()
                .unwrap_or(WindowLimits::unconstrained()))
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    struct NullWriter;

    impl WindowWriting for NullWriter {
        fn place(
            &self,
            _window_id: WindowId,
            _frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
    }

    struct NullDiagnostics;

    impl DiagnosticsReporting for NullDiagnostics {
        fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
            false
        }

        fn report(&self, _event: DiagnosticEvent) {}
    }

    struct NullStandIns;

    impl StandInPresenter for NullStandIns {
        fn present(&mut self, _stand_in: StandIn, _rect: Rect, _content: StandInContent) {}

        fn dismiss(&mut self, _stand_in: StandIn) {}
    }
}
