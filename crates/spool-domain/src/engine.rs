//! The engine command entry and the engine-level facts around [`KnownSpaces`].

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    ChainEdge, ContainerId, ContainerNode, ContainerSpaceMoveOutcome, ContainerTree,
    DiagnosticsReporting, FloatingLayer, FocusCommand, FocusDirection, FocusOwner,
    KnownSpaceSwitchOutcome, KnownSpaceView, KnownSpaces, LayoutConfig, LayoutMemory,
    LayoutPassReport, LayoutRatioAction, LiveWindow, NodeId, Rect, Size, SlotProfileEditOutcome,
    SpaceId, StandInPresenter, WindowClass, WindowId, WindowInsertError, WindowReading,
    WindowWriting,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EngineCommand {
    Maximize,
    Toggle,
    ToggleFloating,
    Focus {
        command: FocusCommand,
        floating_entry: Option<WindowId>,
    },
    Swap(FocusDirection),
    SwapContainers {
        container_a: crate::ContainerId,
        container_b: crate::ContainerId,
    },
    Insert {
        window_id: WindowId,
        slot: usize,
    },
    InsertFocused(ChainEdge),
    SetSlotProfileRatio {
        slot: usize,
        ratio: f64,
    },
    /// Adjusts the focused window's share of its innermost split.
    AdjustLayoutRatio(LayoutRatioAction),
    ResetSlotProfile,
    UndoSlotProfileReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    StageManager,
}

impl PauseReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StageManager => "stageManager",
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
    Maximized {
        outcome: MaximizeOutcome,
    },
    Paused {
        reason: PauseReason,
    },
    Toggled {
        tiling_enabled: bool,
    },
    ToggledFloating {
        layer: Option<WindowClass>,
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
    Inserted {
        outcome: Result<usize, WindowInsertError>,
    },
    SlotProfileEdited {
        outcome: SlotProfileEditOutcome,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaximizeOutcome {
    Entered,
    Exited,
    NoFocusedWindow,
    Unsupported,
}

impl MaximizeOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Entered => "entered",
            Self::Exited => "exited",
            Self::NoFocusedWindow => "noFocusedWindow",
            Self::Unsupported => "unsupported",
        }
    }
}

/// The engine's command entry and the owner of engine-level facts.
///
/// Per-Space state — Window Chain, Slot Profile, Floating Layer, Focus Owner,
/// `user_floating` and Layout Memory — lives in [`KnownSpaces`] and nowhere
/// else. This type adds only the tiling switch and the screen bounds used by
/// commands that carry no geometry. Reads go through
/// [`EngineState::current_space_view`] or a named projection; writes go through
/// [`KnownSpaces`] behavior operations, so there is no mutable accessor for a
/// Known Space's state.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineState {
    spaces: KnownSpaces,
    tiling_enabled: bool,
    pause_reason: Option<PauseReason>,
    screen_bounds: Rect,
}

impl EngineState {
    pub fn new(config: LayoutConfig) -> Self {
        Self::with_slot_profiles(config, BTreeMap::new())
    }

    pub fn with_slot_profiles(
        config: LayoutConfig,
        profiles: BTreeMap<SpaceId, crate::SlotProfile>,
    ) -> Self {
        Self {
            spaces: KnownSpaces::with_slot_profiles(config, profiles),
            tiling_enabled: true,
            pause_reason: None,
            screen_bounds: Rect::default(),
        }
    }

    pub const fn tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub const fn effective_tiling_enabled(&self) -> bool {
        self.tiling_enabled && self.pause_reason.is_none()
    }

    pub const fn pause_reason(&self) -> Option<PauseReason> {
        self.pause_reason
    }

    /// Applies one stable Stage Manager fact. Returns whether the pause state
    /// changed, so repeated NSWorkspace notifications remain idempotent.
    pub fn set_stage_manager_enabled(&mut self, enabled: bool) -> bool {
        let next = enabled.then_some(PauseReason::StageManager);
        if self.pause_reason == next {
            return false;
        }
        self.pause_reason = next;
        true
    }

    /// Runs one user command.
    ///
    /// Every per-Space read and write below goes through a [`KnownSpaces`]
    /// behavior operation. The only facts this method keeps for itself are the
    /// engine-level ones: the global tiling switch and the screen bounds a
    /// command carries no geometry for.
    pub fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        if let Some(reason) = self.pause_reason
            && !matches!(command, EngineCommand::Toggle | EngineCommand::Maximize)
        {
            return EngineCommandResult::Paused { reason };
        }
        match command {
            EngineCommand::Maximize => EngineCommandResult::Maximized {
                outcome: MaximizeOutcome::Unsupported,
            },
            EngineCommand::Toggle => {
                self.tiling_enabled = !self.tiling_enabled;
                if !self.tiling_enabled {
                    self.spaces.clear_all_layout_memory();
                }
                EngineCommandResult::Toggled {
                    tiling_enabled: self.tiling_enabled,
                }
            }
            EngineCommand::ToggleFloating => EngineCommandResult::ToggledFloating {
                layer: self.spaces.toggle_floating(self.screen_bounds),
            },
            EngineCommand::Focus {
                command,
                floating_entry,
            } => {
                let changed = self
                    .spaces
                    .focus_command(command, floating_entry)
                    .unwrap_or(false);
                EngineCommandResult::Focused {
                    command,
                    owner: self.spaces.focus_owner(),
                    focused_window: self.spaces.focused_window_id(),
                    changed,
                }
            }
            EngineCommand::Swap(direction) => EngineCommandResult::Swapped {
                outcome: self.spaces.swap_focused(direction),
            },
            EngineCommand::SwapContainers {
                container_a,
                container_b,
            } => EngineCommandResult::Swapped {
                outcome: self.spaces.swap_containers(container_a, container_b),
            },
            EngineCommand::Insert { window_id, slot } => EngineCommandResult::Inserted {
                outcome: self.spaces.insert_window(window_id, slot),
            },
            EngineCommand::InsertFocused(edge) => EngineCommandResult::Inserted {
                outcome: self.spaces.insert_focused_at_edge(edge),
            },
            EngineCommand::SetSlotProfileRatio { slot, ratio } => {
                EngineCommandResult::SlotProfileEdited {
                    outcome: self.spaces.set_current_slot_ratio(slot, ratio),
                }
            }
            EngineCommand::AdjustLayoutRatio(action) => EngineCommandResult::SlotProfileEdited {
                outcome: self.spaces.adjust_focused_layout_ratio(action),
            },
            EngineCommand::ResetSlotProfile => EngineCommandResult::SlotProfileEdited {
                outcome: self.spaces.reset_current_slot_profile(),
            },
            EngineCommand::UndoSlotProfileReset => EngineCommandResult::SlotProfileEdited {
                outcome: self.spaces.undo_current_slot_profile_reset(),
            },
        }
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

    /// Record a window rule's class override. It sits in front of the
    /// classifier until the user toggles the window or it disappears.
    pub fn set_rule_class_override(&mut self, window_id: WindowId, class: crate::WindowClass) {
        self.spaces.set_rule_class_override(window_id, class);
    }

    pub fn clear_rule_class_override(&mut self, window_id: WindowId) -> Option<crate::WindowClass> {
        self.spaces.clear_rule_class_override(window_id)
    }

    pub fn rule_class_override(&self, window_id: WindowId) -> Option<crate::WindowClass> {
        self.spaces.rule_class_override(window_id)
    }

    pub fn retain_rule_class_overrides(&mut self, open: &BTreeSet<WindowId>) {
        self.spaces.retain_rule_class_overrides(open);
    }

    /// The user toggled a rule-ignored window: adopt it as user-floating.
    pub fn adopt_rule_ignored_window(&mut self, window_id: WindowId) -> Option<crate::WindowClass> {
        self.spaces.adopt_rule_ignored_window(window_id)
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

    pub fn remove_window(&mut self, window_id: WindowId) {
        self.spaces.remove_window(window_id);
    }

    pub fn reconcile_live_window(&mut self, live: &LiveWindow, screen_bounds: Rect) -> WindowClass {
        self.screen_bounds = screen_bounds;
        self.spaces
            .reconcile_live_window(live, screen_bounds)
            .unwrap_or(WindowClass::Ignored)
    }

    /// Classify and insert one window into the named Space without making it
    /// current. The appeared-window fast path passes the Space a live
    /// membership read names, which may be another display's Visible Space.
    pub fn reconcile_live_window_in_space(
        &mut self,
        space: SpaceId,
        live: &LiveWindow,
        screen_bounds: Rect,
    ) -> Option<WindowClass> {
        self.spaces
            .reconcile_live_window_in_space(space, live, screen_bounds)
    }

    /// The single write a settled pass would owe one window; see
    /// [`KnownSpaces::planned_window_write`].
    pub fn planned_window_write(
        &self,
        space: SpaceId,
        window_id: WindowId,
        limits: crate::WindowLimits,
        live_frame: Option<Rect>,
        screen_bounds: Rect,
    ) -> Option<crate::PlannedWindowWrite> {
        self.spaces
            .planned_window_write(space, window_id, limits, live_frame, screen_bounds)
    }

    pub fn reconcile_live_windows(
        &mut self,
        live_windows: &[LiveWindow],
        screen_bounds: Rect,
    ) -> Vec<crate::LiveWindowReconcileOutcome> {
        self.screen_bounds = screen_bounds;
        self.spaces
            .reconcile_live_windows(live_windows, screen_bounds)
    }

    pub fn current_space(&self) -> Option<SpaceId> {
        self.spaces.current_space()
    }

    /// Read-only projection of the current Known Space: its Tree, Floating
    /// Layer, Focus Owner, `user_floating` set and Layout Memory.
    ///
    /// Pointer interaction, the focus bubble and the system probe read the Space
    /// they act on here. `None` means no Known Space is active, so there is no
    /// Tree to hit-test and no Layout Memory to resolve Slot interaction rects from; callers
    /// decide what a pointer event means in that state instead of inspecting an
    /// empty projection that pretends to be Space.
    pub fn current_space_view(&self) -> Option<KnownSpaceView<'_>> {
        self.spaces.current_view()
    }

    pub fn view(&self, space: SpaceId) -> Option<KnownSpaceView<'_>> {
        self.spaces.view(space)
    }

    /// The **raw** Focus Owner the current Known Space stores, or
    /// [`FocusOwner::None`] while no Known Space is active.
    ///
    /// Raw means exactly what the command path just set: a command that focused
    /// a Floating entry reports that entry back even before it enters the layer.
    /// [`EngineState::focus_owner_for_space`] is the legalized read.
    pub fn focus_owner(&self) -> FocusOwner {
        self.spaces.focus_owner()
    }

    /// The **legalized** Focus Owner of a Known Space: the stored owner while it
    /// still exists, then the Tree's focused node, then the Floating Layer's MRU
    /// entry. Unlike [`EngineState::focus_owner`] it never reports a stale owner.
    pub fn focus_owner_for_space(&self, space: SpaceId) -> FocusOwner {
        self.spaces.focus_owner_for_space(space)
    }

    pub fn tree_for_space(&self, space: SpaceId) -> Option<ContainerTree> {
        self.spaces.tree_for_space(space)
    }

    pub fn floating_layer_for_space(&self, space: SpaceId) -> Option<&FloatingLayer> {
        self.spaces.floating_layer_for_space(space)
    }

    pub fn layout_memory_for_space(&self, space: SpaceId) -> Option<&LayoutMemory> {
        self.spaces.layout_memory_for_space(space)
    }

    pub fn slot_profile_for_space(&self, space: SpaceId) -> Option<&crate::SlotProfile> {
        self.spaces.slot_profile_for_space(space)
    }

    pub fn slot_profiles(&self) -> BTreeMap<SpaceId, crate::SlotProfile> {
        self.spaces.slot_profiles()
    }

    pub fn set_slot_profile(&mut self, space: SpaceId, profile: crate::SlotProfile) {
        self.spaces.set_slot_profile(space, profile);
    }

    /// Windows managed by any Known Space, in either layer.
    pub fn managed_window_ids(&self) -> Vec<WindowId> {
        self.spaces.managed_window_ids()
    }

    /// Tiling windows managed by any Known Space.
    pub fn tiling_window_ids(&self) -> Vec<WindowId> {
        self.spaces.tiling_window_ids()
    }

    pub fn parked_window_ids(&self) -> Vec<WindowId> {
        self.spaces.parked_window_ids()
    }

    /// Every window this engine parked, with its known offscreen frame and the
    /// Known Space that recorded the park. The hot-plug rescue judges these
    /// frames against the *current* display set (Spec §5.2).
    pub fn parked_frames(&self) -> Vec<(WindowId, Rect, SpaceId)> {
        self.spaces.parked_frames()
    }

    /// Rewrite a parked window's remembered offscreen frame after a display
    /// topology change. Returns whether a Space recorded the park. This never
    /// changes Space membership and never touches a window the engine did not
    /// park.
    pub fn reanchor_parked_window(&mut self, window_id: WindowId, frame: Rect) -> bool {
        self.spaces.reanchor_parked_window(window_id, frame)
    }

    /// The configured offscreen corner every park frame is anchored to.
    pub fn offscreen_corner(&self) -> crate::OffscreenCorner {
        self.spaces.config().offscreen_corner
    }

    pub fn parks_real_window(&self, window_id: WindowId) -> bool {
        self.spaces.parks_real_window(window_id)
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

    pub fn switch_space(&mut self, space: SpaceId) -> KnownSpaceSwitchOutcome {
        self.spaces.switch_space(space)
    }

    pub fn ensure_space(&mut self, space: SpaceId) {
        self.spaces.ensure_space(space);
    }

    /// Drops a window from every Known Space except `keep`; see
    /// [`KnownSpaces::forget_window_in_other_spaces`]. Reports whether another
    /// Known Space still held the window.
    pub fn forget_from_other_spaces(&mut self, window_id: WindowId, keep: SpaceId) -> bool {
        self.spaces.forget_window_in_other_spaces(window_id, keep)
    }

    pub fn forget_windows_from_other_spaces(
        &mut self,
        window_ids: &[WindowId],
        keep: SpaceId,
    ) -> bool {
        self.spaces.forget_windows_in_other_spaces(window_ids, keep)
    }

    pub fn initialized_spaces(&self) -> Vec<SpaceId> {
        self.spaces.known_spaces()
    }

    pub fn remove_from_space(&mut self, space: SpaceId, window_id: WindowId) {
        self.spaces.remove_from_space(space, window_id);
    }

    pub fn remove_windows_from_space(&mut self, space: SpaceId, window_ids: &[WindowId]) {
        self.spaces.remove_windows_from_space(space, window_ids);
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

    /// Moves a chain member to a 1-based slot; see
    /// [`KnownSpaces::insert_window_at_slot`].
    pub fn insert_window_at_slot(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        slot: std::num::NonZeroUsize,
    ) -> Option<usize> {
        self.spaces.insert_window_at_slot(space, window_id, slot)
    }

    /// The container holding `window_id`, used by rule moves.
    pub fn window_container_id(&self, window_id: WindowId) -> Option<(SpaceId, ContainerId)> {
        self.spaces.window_container_id(window_id)
    }

    pub fn container_window_ids(
        &self,
        space: SpaceId,
        container_id: ContainerId,
    ) -> Option<Vec<WindowId>> {
        self.spaces.container_window_ids(space, container_id)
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

    /// World-import seam: imports a fixture or probe tree's leaf order and
    /// ratios into the current Known Space's Window Chain and Slot Profile.
    ///
    /// The imported tree is discarded. No runtime path may call this only
    /// `#[cfg(test)]` fixtures and the `spool_system_probe` binaries use it.
    /// `scripts/check-workspace` fails on any other caller.
    pub fn set_tree_root(&mut self, root: Option<ContainerNode>) {
        self.spaces.set_tree_root(root);
    }

    pub fn set_focused_node(&mut self, node_id: Option<NodeId>) {
        self.spaces.set_focused_node(node_id);
    }

    pub fn set_focused_window(&mut self, window_id: Option<WindowId>) {
        self.spaces.set_focused_window(window_id);
    }

    pub fn adjust_ratio(
        &mut self,
        split_id: NodeId,
        child_index: usize,
        delta: f64,
        min_size: Size,
        parent_rect: Rect,
    ) -> bool {
        self.spaces
            .adjust_ratio(split_id, child_index, delta, min_size, parent_rect)
    }

    pub fn swap_windows(&mut self, first: WindowId, second: WindowId) -> bool {
        self.spaces.swap_windows(first, second)
    }

    /// World-import seam: drops the recorded layout facts of every Known Space.
    ///
    /// No runtime path may call this. Only `#[cfg(test)]` fixtures clear every
    /// Space at once; production drops one Space's facts through
    /// [`KnownSpaces::clear_current_layout_memory`] and the global tiling switch
    /// through the engine command path. `scripts/check-workspace` fails on any
    /// other caller.
    pub fn clear_layout_memory(&mut self) {
        self.spaces.clear_all_layout_memory();
    }

    /// Re-arm every Known Space's stalled-write episodes. Manual Reconcile
    /// calls this so an application-clamped window is rewritten once more on
    /// explicit user request instead of waiting for its target to change.
    pub fn rearm_clamped_layout_windows(&mut self) {
        self.spaces.rearm_clamped_layout_windows();
    }

    /// Layout configuration is engine-level: every Known Space observes the new
    /// configuration, and later Known Spaces inherit it.
    pub fn update_layout_config(&mut self, update: impl FnOnce(&mut LayoutConfig)) {
        let mut config = self.spaces.config().clone();
        update(&mut config);
        self.spaces.set_config(config);
    }

    pub fn floating_move_step(&self) -> f64 {
        self.spaces.config().floating_move_step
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

    /// The settled pass with the presentation strategy (ADR-0042, ticket 02).
    pub fn apply_layout_with_transitions(
        &mut self,
        facts: crate::PassFacts,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        presentation: &mut dyn crate::LayoutPresentation,
    ) -> (LayoutPassReport, Vec<crate::TransitionBegin>) {
        self.spaces.apply_layout_with_transitions(
            facts,
            desktop,
            writer,
            diagnostics,
            standins,
            presentation,
        )
    }

    /// Land one finished transition timeline (ADR-0041, ticket 02).
    // Mirrors the domain landing's parameter list; bundling into a struct
    // would only move the same eight facts around (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        self.spaces.land_transition_window(
            space,
            window_id,
            target,
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
        )
    }

    /// Land one finished transition whose window's Space is no longer visible
    /// (ticket 06): same two-leg landing through the off-Space locator.
    // Mirrors the domain landing's parameter list (restore.rs precedent).
    #[allow(clippy::too_many_arguments)]
    pub fn land_transition_window_off_space(
        &mut self,
        space: SpaceId,
        window_id: WindowId,
        target: Rect,
        screen_bounds: Rect,
        offscreen_corner: crate::OffscreenCorner,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> bool {
        self.spaces.land_transition_window_off_space(
            space,
            window_id,
            target,
            screen_bounds,
            offscreen_corner,
            writer,
            diagnostics,
            standins,
        )
    }

    pub fn apply_layout_in_space(
        &mut self,
        space: SpaceId,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces.apply_layout_in_space(
            space,
            screen_bounds,
            desktop,
            writer,
            diagnostics,
            standins,
        )
    }

    /// Apply a resolved Maximize exit plan without reading live window facts.
    /// Callers build the placements from the Window Chain and Layout Memory so
    /// the exit lands in the same command even though Maximize's own writes
    /// invalidated the Accessibility snapshot.
    pub fn apply_maximize_exit_placements(
        &mut self,
        space: SpaceId,
        placements: &[crate::MaximizeExitPlacement],
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_maximize_exit_placements(space, placements, writer, diagnostics, standins)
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

    /// The interactive pass with the presentation strategy (ADR-0042,
    /// ticket 04): the pointer-command landing whose changed windows may
    /// begin transitions.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_interactive_layout_with_transitions(
        &mut self,
        facts: crate::PassFacts,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
        presentation: &mut dyn crate::LayoutPresentation,
        write_through: &BTreeSet<WindowId>,
    ) -> (LayoutPassReport, Vec<crate::TransitionBegin>) {
        self.spaces.apply_interactive_layout_with_transitions(
            facts,
            writer,
            diagnostics,
            standins,
            presentation,
            write_through,
        )
    }

    pub fn apply_maximize_layout(
        &mut self,
        screen_bounds: Rect,
        desktop: &dyn WindowReading,
        writer: &dyn WindowWriting,
        diagnostics: &dyn DiagnosticsReporting,
        standins: &mut dyn StandInPresenter,
    ) -> LayoutPassReport {
        self.spaces
            .apply_maximize_layout(screen_bounds, desktop, writer, diagnostics, standins)
    }

    pub fn maximize_for_space(&self, space: SpaceId) -> Option<&crate::MaximizeState> {
        self.spaces.maximize_for_space(space)
    }

    pub fn maximize_target(&self) -> Option<WindowId> {
        self.spaces.maximize_target()
    }

    pub fn is_maximizing(&self) -> bool {
        self.spaces.is_maximizing()
    }

    pub fn start_maximize(
        &mut self,
        target: WindowId,
        target_return_frame: Rect,
        parked_return_frames: BTreeMap<WindowId, Rect>,
    ) -> Option<crate::MaximizeState> {
        self.spaces
            .start_maximize(target, target_return_frame, parked_return_frames)
    }

    pub fn stop_maximize(&mut self) -> Option<crate::MaximizeExit> {
        self.spaces.stop_maximize()
    }

    pub fn stop_maximize_in_space(&mut self, space: SpaceId) -> Option<crate::MaximizeExit> {
        self.spaces.stop_maximize_in_space(space)
    }

    pub fn maximizing_spaces(&self) -> Vec<SpaceId> {
        self.spaces.maximizing_spaces()
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineCommand, EngineCommandResult, EngineState, PauseReason};
    use crate::{
        FocusCommand, FocusDirection, FocusOwner, LayoutConfig, Rect, SpaceId, WindowClass,
        WindowId,
    };

    fn engine() -> EngineState {
        let mut engine = EngineState::new(LayoutConfig::default());
        engine.ensure_space(SpaceId(1));
        engine.switch_space(SpaceId(1));
        engine.retile(
            &[WindowId(1), WindowId(2), WindowId(3)],
            Rect::new(0.0, 0.0, 1000.0, 800.0),
        );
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
    fn stage_manager_pauses_effective_tiling_without_changing_user_layout_facts() {
        let mut engine = engine();
        let window_ids = engine.current_space_view().unwrap().window_ids();
        let profile = engine.current_space_view().unwrap().slot_profile().clone();
        let focus = engine.focus_owner();

        assert!(engine.set_stage_manager_enabled(true));
        assert!(engine.tiling_enabled());
        assert!(!engine.effective_tiling_enabled());
        assert_eq!(engine.pause_reason(), Some(PauseReason::StageManager));

        let view = engine.current_space_view().unwrap();
        assert_eq!(view.window_ids(), window_ids);
        assert_eq!(view.slot_profile(), &profile);
        assert_eq!(engine.focus_owner(), focus);

        assert!(!engine.set_stage_manager_enabled(true));
        assert!(!engine.effective_tiling_enabled());
        assert!(engine.set_stage_manager_enabled(false));
        assert!(engine.effective_tiling_enabled());
        assert_eq!(engine.pause_reason(), None);
    }

    #[test]
    fn paused_engine_rejects_layout_commands_but_still_accepts_user_toggle() {
        let mut engine = engine();
        engine.set_stage_manager_enabled(true);

        assert_eq!(
            engine.execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Paused {
                reason: PauseReason::StageManager
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::Paused {
                reason: PauseReason::StageManager
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            }),
            EngineCommandResult::Paused {
                reason: PauseReason::StageManager
            }
        );
        assert_eq!(
            engine.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        );
        assert!(!engine.effective_tiling_enabled());
        assert_eq!(engine.pause_reason(), Some(PauseReason::StageManager));
    }

    #[test]
    fn window_chain_has_a_fixed_orientation_and_slot_profile() {
        let engine = engine();
        let view = engine.current_space_view().unwrap();
        assert_eq!(
            view.spine_tree().root().unwrap().orientation(),
            Some(crate::SplitOrientation::Horizontal)
        );
        assert_eq!(view.slot_profile().ratio(0), crate::DEFAULT_SLOT_RATIO);
    }

    #[test]
    fn focus_is_stored_by_window_identity_and_directional_focus_stays_in_the_chain() {
        let mut engine = engine();
        engine.set_focused_window(Some(WindowId(1)));
        assert!(matches!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Right,
                floating_entry: None,
            }),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(WindowId(2)),
                focused_window: Some(WindowId(2)),
                ..
            }
        ));
        assert!(matches!(
            engine.execute(EngineCommand::Focus {
                command: FocusCommand::Down,
                floating_entry: None,
            }),
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(WindowId(3)),
                focused_window: Some(WindowId(3)),
                ..
            }
        ));
        assert_eq!(engine.focus_owner(), FocusOwner::Tiling(WindowId(3)));
    }

    #[test]
    fn toggling_floating_removes_the_window_from_the_chain_and_keeps_its_slot_profile() {
        let mut engine = engine();
        engine.set_focused_window(Some(WindowId(2)));
        assert!(matches!(
            engine.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating {
                layer: Some(WindowClass::Floating)
            }
        ));
        let view = engine.current_space_view().unwrap();
        assert_eq!(
            view.window_chain().window_ids(),
            vec![WindowId(1), WindowId(3)]
        );
        assert!(view.floating_layer().contains(WindowId(2)));
        assert_eq!(
            view.slot_profile().ratios(),
            &[crate::DEFAULT_SLOT_RATIO, crate::DEFAULT_SLOT_RATIO]
        );
        assert_eq!(engine.focus_owner(), FocusOwner::Floating(WindowId(2)));
    }

    #[test]
    fn switching_spaces_preserves_each_chain_and_profile() {
        let mut engine = engine();
        let profile = crate::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
        engine.set_slot_profile(SpaceId(1), profile.clone());
        engine.ensure_space(SpaceId(2));
        engine.switch_space(SpaceId(2));
        engine.retile(&[WindowId(8)], Rect::new(0.0, 0.0, 1000.0, 800.0));
        engine.switch_space(SpaceId(1));
        let view = engine.current_space_view().unwrap();
        assert_eq!(
            view.window_chain().window_ids(),
            vec![WindowId(1), WindowId(2), WindowId(3)]
        );
        assert_eq!(view.slot_profile(), &profile);
        engine.switch_space(SpaceId(2));
        assert_eq!(
            engine
                .current_space_view()
                .unwrap()
                .window_chain()
                .window_ids(),
            vec![WindowId(8)]
        );
    }
}
