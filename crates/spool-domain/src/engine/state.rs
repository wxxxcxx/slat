use super::types::{EngineCommand, EngineCommandResult, MaximizeOutcome, PauseReason};
use crate::{
    FloatingLayer, FocusOwner, KnownSpaceView, KnownSpaces, LayoutConfig, LayoutMemory, LiveWindow,
    Rect, SpaceId, WindowClass, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};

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
    pub(super) spaces: KnownSpaces,
    pub(super) tiling_enabled: bool,
    pub(super) pause_reason: Option<PauseReason>,
    pub(super) screen_bounds: Rect,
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

    pub fn tree_for_space(&self, space: SpaceId) -> Option<crate::ContainerTree> {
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
}
