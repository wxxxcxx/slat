//! Engine orchestration split across startup, reconcile, interaction,
//! shutdown, and diagnostic modules.

mod diagnostics;
mod interaction;
mod reconcile;
mod shutdown;
mod startup;
#[cfg(test)]
mod tests;

pub(crate) use diagnostics::FileDiagnostics;

use crate::debug_seam::e2e_empty_desktop;
use crate::standin_host::EngineStandIns;
use spool_domain::{
    ContainerId, ContainerMoveOutcome, ContainerSwapOutcome, ContainerSwapRejection,
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayFocusOutcome, DisplayId,
    DisplayInfo, DisplayTarget, DragGesture, EngineCommand, EngineCommandResult, EngineState,
    FloatingGeometry, FocusBackdropPlacement, FocusBackdropPresenting, FocusDirection, FocusOwner,
    GeometryOutcome, InteractionPresenting, LayoutConfig, PointerEventObserving, PointerReading,
    PointerWriting, ProcessId, ReconcileGate, ReconcileScheduler, Rect, SharedDragGate,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching, SpaceTarget, SplitHandleDrag,
    SyncStep, SystemEventObserving, WindowFilterOptions, WindowId, WindowLayer,
    WindowObservationFailure, WindowObserving, WindowReading, WindowSpaceMoveOutcome,
    WindowSpaceMoving, WindowWriteError, WindowWriting, resolve_display_target,
    resolve_space_target, split_handle_placements,
};
#[cfg(debug_assertions)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

const LAYOUT_GEOMETRY_ECHO_WINDOW: Duration = Duration::from_secs(2);

pub(crate) trait EngineDesktop:
    WindowReading
    + DisplayAndSpaceReading
    + PointerReading
    + PointerWriting
    + SpaceSwitching
    + WindowSpaceMoving
{
}

struct InteractiveWindowWriter<'a, W>(&'a W);

impl<W: WindowWriting> WindowWriting for InteractiveWindowWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.0.place_interactive(window_id, frame)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.place_interactive(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.park_interactive(window_id, frame)
    }

    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.0.park_interactive(window_id, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.minimize(window_id)
    }
}

impl<T> EngineDesktop for T where
    T: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
{
}

pub(crate) struct EngineUiPorts {
    standins: Box<dyn EngineStandIns>,
    backdrop: Box<dyn FocusBackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
}

pub(crate) struct EngineHostDependencies<D, W, G> {
    pub desktop: D,
    pub writer: W,
    pub diagnostics: G,
    pub desktop_diagnostics: G,
    pub observer: Box<dyn WindowObserving>,
    pub events: Box<dyn SystemEventObserving>,
    pub pointer: Box<dyn PointerEventObserving>,
    pub ui: EngineUiPorts,
}

impl EngineUiPorts {
    pub(crate) fn new(
        standins: Box<dyn EngineStandIns>,
        backdrop: Box<dyn FocusBackdropPresenting>,
        interaction: Box<dyn InteractionPresenting>,
    ) -> Self {
        Self {
            standins,
            backdrop,
            interaction,
        }
    }
}

pub(crate) struct EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    engine: EngineState,
    focus_display_id: Option<DisplayId>,
    suppressed_system_focus: Option<(WindowId, spool_domain::Point)>,
    desktop: D,
    writer: W,
    diagnostics: G,
    desktop_diagnostics: G,
    observer: Box<dyn WindowObserving>,
    events: Box<dyn SystemEventObserving>,
    pointer: Box<dyn PointerEventObserving>,
    standins: Box<dyn EngineStandIns>,
    scheduler: ReconcileScheduler,
    completed_reconciles: u64,
    managed_processes: Vec<ProcessId>,
    backdrop: Box<dyn FocusBackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
    drag: Option<DragGesture>,
    pending_drag_release: Option<PendingDragRelease>,
    drag_gate: SharedDragGate,
    split_handle_drag: SplitHandleDrag,
    desktop_io_enabled: bool,
    floating_geometry_settling: bool,
    floating_display_returns: BTreeMap<(WindowId, DisplayId), FloatingDisplayReturn>,
    session_window_set: Option<BTreeSet<(WindowId, bool)>>,
    last_session_poll: Option<Instant>,
    layout_geometry_echoes: BTreeMap<WindowId, Instant>,
    #[cfg(debug_assertions)]
    e2e_geometry_outcomes: VecDeque<GeometryOutcome>,
    restore_outcome: Option<usize>,
}

const DRAG_RELEASE_FACT_WINDOW: Duration = Duration::from_millis(500);

struct PendingDragRelease {
    gesture: DragGesture,
    expires_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct FloatingDisplayReturn {
    transferred_frame: Rect,
    original_frame: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShutdownReport {
    pub unrestored: usize,
    pub restore_executed: bool,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn new(config: LayoutConfig, dependencies: EngineHostDependencies<D, W, G>) -> Self {
        let EngineHostDependencies {
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            ui,
        } = dependencies;
        Self {
            engine: EngineState::new(config),
            focus_display_id: None,
            suppressed_system_focus: None,
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
            standins: ui.standins,
            scheduler: ReconcileScheduler::new(),
            completed_reconciles: 0,
            managed_processes: Vec::new(),
            backdrop: ui.backdrop,
            interaction: ui.interaction,
            drag: None,
            pending_drag_release: None,
            drag_gate: SharedDragGate::default(),
            split_handle_drag: SplitHandleDrag::default(),
            desktop_io_enabled: true,
            floating_geometry_settling: false,
            floating_display_returns: BTreeMap::new(),
            session_window_set: None,
            last_session_poll: None,
            layout_geometry_echoes: BTreeMap::new(),
            #[cfg(debug_assertions)]
            e2e_geometry_outcomes: VecDeque::new(),
            restore_outcome: None,
        }
    }

    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
        if self.floating_geometry_settling {
            return match command {
                EngineCommand::Toggle => EngineCommandResult::Toggled {
                    tiling_enabled: self.engine.tiling_enabled(),
                },
                EngineCommand::ToggleFloating => {
                    EngineCommandResult::ToggledFloating { layer: None }
                }
                EngineCommand::Layout(orientation) => EngineCommandResult::Layout {
                    status: spool_domain::LayoutCommandStatus::Unchanged,
                    orientation,
                },
                EngineCommand::Focus { command, .. } => EngineCommandResult::Focused {
                    command,
                    owner: self.engine.focus_owner(),
                    focused_window: self.engine.focused_window_id(),
                    changed: false,
                },
                EngineCommand::Swap(_)
                | EngineCommand::SwapWindow(_)
                | EngineCommand::SwapContainers { .. } => EngineCommandResult::Swapped {
                    outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::Busy),
                },
            };
        }
        let result = self.engine.execute(command);
        match result {
            EngineCommandResult::Toggled {
                tiling_enabled: true,
            } => self.retile_and_apply(),
            EngineCommandResult::Toggled {
                tiling_enabled: false,
            } => {
                self.standins.dismiss_all();
                self.backdrop.present(None, None);
                self.cancel_all_pointer_interactions();
            }
            EngineCommandResult::ToggledFloating { layer: Some(_) } => {
                self.apply_current_layout();
                self.retain_managed_standins();
                if let Some(window_id) = self.focused_window_id() {
                    self.activate_window(window_id);
                }
                if self.engine.focus_owner().is_floating() {
                    self.raise_floating_windows();
                }
                self.present_focus_backdrop();
            }
            EngineCommandResult::ToggledFloating { layer: None } => {
                self.present_focus_backdrop();
            }
            EngineCommandResult::Layout {
                status: spool_domain::LayoutCommandStatus::Changed,
                ..
            } => self.apply_current_layout(),
            EngineCommandResult::Layout { .. } => {}
            EngineCommandResult::Focused {
                focused_window,
                owner,
                ..
            } => {
                if let Some(window_id) = focused_window {
                    self.activate_window(window_id);
                }
                if owner.is_floating() {
                    self.raise_floating_windows();
                }
                self.present_focus_backdrop();
            }
            EngineCommandResult::Swapped { outcome } => {
                if matches!(outcome, ContainerSwapOutcome::Swapped { .. }) {
                    self.apply_current_layout();
                }
            }
        }
        result
    }

    pub(crate) fn move_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, false)
    }

    pub(crate) fn resize_floating(&mut self, direction: FocusDirection) -> Option<GeometryOutcome> {
        self.apply_floating_geometry(direction, true)
    }

    fn apply_floating_geometry(
        &mut self,
        direction: FocusDirection,
        resize: bool,
    ) -> Option<GeometryOutcome> {
        if self.floating_geometry_settling {
            return None;
        }
        #[cfg(debug_assertions)]
        if !self.desktop_io_enabled {
            return self.e2e_geometry_outcomes.pop_front();
        }
        if !self.desktop_io_enabled {
            return None;
        }
        let window_id = self.engine.focus_owner().floating_window_id()?;
        let live = self.desktop.live_window(window_id).ok().flatten()?;
        if (resize && !live.is_resizable) || (!resize && !live.is_movable) {
            return Some(GeometryOutcome::Refused);
        }
        let before = live.frame?;
        let requested = if resize {
            FloatingGeometry::resize_target(before, direction)
        } else {
            FloatingGeometry::move_target(before, direction)
        };

        self.floating_geometry_settling = true;
        self.scheduler.set_gate(ReconcileGate::Settling, false);
        let write_result = self.writer.place(window_id, requested, false);
        let observed = self.await_floating_geometry(window_id, before);
        self.scheduler.set_gate(ReconcileGate::Settling, true);
        self.floating_geometry_settling = false;

        if let Err(error) = write_result {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            fields.insert("reason".into(), error.to_string());
            self.desktop_diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
                "floating geometry write refused",
                fields,
                BTreeMap::new(),
            ));
        }
        Some(FloatingGeometry::outcome(
            before,
            requested,
            observed.unwrap_or(before),
        ))
    }

    fn await_floating_geometry(&self, window_id: WindowId, before: Rect) -> Option<Rect> {
        let deadline = Instant::now() + Duration::from_millis(spool_domain::SETTLE_TIMEOUT_MILLIS);
        loop {
            if let Ok(Some(live)) = self.desktop.live_window(window_id)
                && let Some(current) = live.frame
                && !FloatingGeometry::rects_equal(current, before)
            {
                return Some(current);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(
                spool_domain::SETTLE_POLL_INTERVAL_MILLIS,
            ));
        }
    }

    pub(crate) fn set_gate(&mut self, gate: ReconcileGate, open: bool) {
        self.scheduler.set_gate(gate, open);
    }

    pub(crate) fn is_floating_geometry_settling(&self) -> bool {
        self.floating_geometry_settling
    }

    #[cfg(test)]
    pub(crate) fn set_floating_geometry_settling_for_test(&mut self, settling: bool) {
        self.floating_geometry_settling = settling;
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.engine.tiling_enabled()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.tree().all_window_ids().len())
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        self.engine
            .current_space_view()
            .map_or(0, |view| view.floating_layer().len())
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<WindowId> {
        self.engine
            .current_space_view()
            .map(|view| view.floating_layer().order().to_vec())
            .unwrap_or_default()
    }

    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.engine.focused_window_id()
    }

    pub(crate) fn engine_loop_status(
        &self,
        mut status: spool_ipc::EngineLoopStatus,
    ) -> spool_ipc::EngineLoopStatus {
        status.dirty_reason_counts = self
            .scheduler
            .dirty_reason_counts()
            .iter()
            .map(|(reason, count)| (reason.as_str().into(), *count))
            .collect();
        status.completed_reconciles = self.completed_reconciles;
        status
    }
    pub(crate) fn switch_space_target(&mut self, target: SpaceTarget) -> SpaceSwitchCommandOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return SpaceSwitchCommandOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return SpaceSwitchCommandOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            return SpaceSwitchCommandOutcome::Failed;
        };
        if self.engine.current_space() == Some(resolved.space)
            && resolved.display.current_space == Some(resolved.space)
        {
            self.focus_display_id = Some(resolved.display.id.clone());
            return SpaceSwitchCommandOutcome::Noop;
        }
        let outcome = self
            .desktop
            .switch_space(resolved.space, &resolved.display.id);
        match outcome {
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {
                self.engine.ensure_space(resolved.space);
                self.engine.switch_space(resolved.space);
                self.adopt_space_if_needed(resolved.space, &resolved.display);
                self.apply_layout_for(&resolved.display);
                match self.try_activate_focused_container(
                    resolved.space,
                    "space switch activation refused",
                ) {
                    Ok(true) => self.suppressed_system_focus = None,
                    Ok(false) => {
                        let focused = self
                            .desktop
                            .focused_window()
                            .ok()
                            .flatten()
                            .map(|window| window.id());
                        let pointer = self.desktop.pointer_location().unwrap_or_default();
                        self.suppressed_system_focus =
                            focused.map(|window_id| (window_id, pointer));
                    }
                    Err(()) => return SpaceSwitchCommandOutcome::SwitchedFocusFailed,
                }
                self.focus_display_id = Some(resolved.display.id.clone());
                SpaceSwitchCommandOutcome::Switched
            }
            SpaceSwitchOutcome::Unsupported => SpaceSwitchCommandOutcome::Unsupported,
            SpaceSwitchOutcome::Failed => SpaceSwitchCommandOutcome::Failed,
        }
    }

    pub(crate) fn focus_display_target(&mut self, target: DisplayTarget) -> DisplayFocusOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return DisplayFocusOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return DisplayFocusOutcome::Failed;
        };
        let target_display = match &target {
            DisplayTarget::Direction(_) => {
                let Some(display) = resolve_display_target(&displays, &focus_display.id, &target)
                else {
                    return DisplayFocusOutcome::NoNeighbour;
                };
                display
            }
            DisplayTarget::Id(display_id) => {
                let Some(display) = displays.iter().find(|display| &display.id == display_id)
                else {
                    return DisplayFocusOutcome::Failed;
                };
                display.clone()
            }
        };
        if target_display.id == focus_display.id {
            return DisplayFocusOutcome::Noop;
        }
        let Some(target_space) = target_display.current_space else {
            return DisplayFocusOutcome::Failed;
        };
        let candidates = match self.focus_display_candidates(&target_display, target_space) {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("display focus windows unreadable", error);
                return DisplayFocusOutcome::Failed;
            }
        };
        let remembered_split_for = |frontmost| {
            let FocusOwner::Tiling(node_id) = self.engine.focus_owner_for_space(target_space)
            else {
                return None;
            };
            let node = self
                .engine
                .tree_for_space(target_space)?
                .find_node(node_id)?;
            (node.is_split()
                && node
                    .all_leaves()
                    .iter()
                    .any(|(_, window_id)| *window_id == frontmost))
            .then_some(node_id)
        };
        let mut activation_window = None;
        let mut remembered_split = None;
        let mut attempted_windows = BTreeSet::new();
        let mut vanished_windows = BTreeSet::new();
        for window in &candidates {
            let frontmost = window.id();
            let split = remembered_split_for(frontmost);
            let mut activation_targets = Vec::new();
            if let Some(node_id) = split {
                if let Some(active) =
                    self.active_window_in_container(target_space, ContainerId::tiling(node_id))
                {
                    activation_targets.push(active);
                }
                if let Some(node) = self
                    .engine
                    .tree_for_space(target_space)
                    .and_then(|tree| tree.find_node(node_id))
                {
                    let existing = activation_targets.iter().copied().collect::<BTreeSet<_>>();
                    activation_targets.extend(
                        node.all_leaves()
                            .into_iter()
                            .map(|(_, window_id)| window_id)
                            .filter(|window_id| !existing.contains(window_id)),
                    );
                }
            } else {
                activation_targets.push(frontmost);
            }

            for candidate in activation_targets {
                if !attempted_windows.insert(candidate) {
                    continue;
                }
                match self.writer.activate(candidate) {
                    Ok(()) => {
                        activation_window = Some(candidate);
                        remembered_split = split;
                        break;
                    }
                    Err(WindowWriteError::WindowNotFound(_)) => {
                        vanished_windows.insert(candidate);
                    }
                    Err(error) => {
                        self.report_window_error(
                            "display focus activation refused",
                            candidate,
                            error.to_string(),
                        );
                        return DisplayFocusOutcome::Failed;
                    }
                }
            }
            if activation_window.is_some() {
                break;
            }
        }
        if activation_window.is_some() {
            self.suppressed_system_focus = None;
        } else {
            let previous_system_focus = match self.desktop.focused_window() {
                Ok(Some(window)) => Some(window.id()),
                Ok(None) => None,
                Err(error) => {
                    self.report_error("focused window unreadable", error.to_string());
                    return DisplayFocusOutcome::Failed;
                }
            };
            let center = spool_domain::Point::new(
                target_display.visible_frame.origin.x
                    + target_display.visible_frame.size.width / 2.0,
                target_display.visible_frame.origin.y
                    + target_display.visible_frame.size.height / 2.0,
            );
            if let Err(error) = self.desktop.warp_pointer(center) {
                self.report_error("pointer move refused", error.to_string());
                return DisplayFocusOutcome::Failed;
            }
            self.suppressed_system_focus =
                previous_system_focus.map(|window_id| (window_id, center));
        }

        self.engine.ensure_space(target_space);
        self.engine.switch_space(target_space);
        for window_id in &vanished_windows {
            self.engine.remove_from_space(target_space, *window_id);
        }
        let live_candidates = candidates
            .iter()
            .filter(|window| !vanished_windows.contains(&window.id()))
            .cloned()
            .collect::<Vec<_>>();
        self.adopt_focus_display_candidates(target_space, &target_display, &live_candidates);
        let restored_split = remembered_split.filter(|node_id| {
            self.engine
                .tree_for_space(target_space)
                .and_then(|tree| tree.find_node(*node_id))
                .is_some_and(spool_domain::ContainerNode::is_split)
        });
        if let Some(node_id) = restored_split {
            self.engine.set_focused_node(Some(node_id));
        } else if let Some(window_id) = activation_window {
            self.focus_window_in_current_space(window_id);
        }
        self.focus_display_id = Some(target_display.id.clone());
        self.apply_layout_for(&target_display);
        DisplayFocusOutcome::Focused
    }

    pub(crate) fn move_focused_container_to_space(
        &mut self,
        target: SpaceTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(resolved, focus_display, follow)
    }

    pub(crate) fn move_focused_container_to_display(
        &mut self,
        target: DisplayTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(target_display) = resolve_display_target(&displays, &focus_display.id, &target)
        else {
            return ContainerMoveOutcome::NoNeighbour;
        };
        let Some(space) = target_display.current_space else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(
            spool_domain::ResolvedSpaceTarget {
                display: target_display,
                space,
            },
            focus_display,
            follow,
        )
    }

    fn move_focused_container_to_resolved_space(
        &mut self,
        target: spool_domain::ResolvedSpaceTarget,
        source_display: DisplayInfo,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let Some(container_id) = self.focused_container_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        // KnownSpaces answers which Known Space owns the Container, so no
        // multi-tree scan has to guess the source.
        let Some(source_space) = self.engine.container_space(container_id) else {
            return ContainerMoveOutcome::Failed;
        };
        if source_space == target.space {
            return ContainerMoveOutcome::Noop;
        }
        let Some(window_ids) = self.engine.container_window_ids(source_space, container_id) else {
            return ContainerMoveOutcome::Failed;
        };
        if window_ids.is_empty() {
            return ContainerMoveOutcome::Failed;
        }
        let floating_geometry = match self.floating_frame_for_transfer(
            container_id,
            &source_display,
            &target.display,
        ) {
            Ok(frame) => frame,
            Err((window_id, reason)) => {
                self.report_window_error(
                    "floating container cross-display geometry unreadable",
                    window_id,
                    reason,
                );
                return ContainerMoveOutcome::Failed;
            }
        };
        match self
            .desktop
            .move_windows_to_space(&window_ids, target.space)
        {
            WindowSpaceMoveOutcome::Unsupported => return ContainerMoveOutcome::Unsupported,
            WindowSpaceMoveOutcome::Failed => return ContainerMoveOutcome::Failed,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {}
        }

        let deadline = Instant::now() + container_move_settle_timeout();
        loop {
            let observed = window_ids
                .iter()
                .filter(|window_id| {
                    self.desktop
                        .spaces_of_window(**window_id)
                        .ok()
                        .flatten()
                        .is_some_and(|spaces| {
                            spaces.contains(&target.space) && !spaces.contains(&source_space)
                        })
                })
                .count();
            if observed == window_ids.len() {
                // The target Space is created only here, once platform
                // membership confirms the move is real.
                self.engine.ensure_space(target.space);
                if let spool_domain::ContainerSpaceMoveOutcome::Rejected(rejection) =
                    self.engine.move_container_to_space(
                        source_space,
                        target.space,
                        container_id,
                        target.display.visible_frame,
                        false,
                    )
                {
                    self.report_error(
                        "container move commit failed",
                        format!(
                            "confirmed platform membership did not match engine container: {rejection:?}"
                        ),
                    );
                    return ContainerMoveOutcome::Failed;
                }
                if let Some((window_id, frame)) = floating_geometry
                    && let Err(error) = self.writer.place(window_id, frame, false)
                {
                    self.report_window_error(
                        "floating container cross-display geometry refused",
                        window_id,
                        error.to_string(),
                    );
                    self.scheduler
                        .mark_dirty(spool_domain::DirtyReason::DisplaysChanged);
                    return ContainerMoveOutcome::MovedGeometryFailed;
                }
                if follow {
                    match self.desktop.switch_space(target.space, &target.display.id) {
                        SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {
                            self.engine.ensure_space(target.space);
                            self.engine.switch_space(target.space);
                            self.focus_display_id = Some(target.display.id.clone());
                            self.adopt_space_if_needed(target.space, &target.display);
                            let Some(window_id) =
                                self.active_window_in_container(target.space, container_id)
                            else {
                                self.report_error(
                                    "followed container has no activatable window",
                                    "moved container exposed no leaf window".into(),
                                );
                                self.restore_follow_source(source_space, &source_display);
                                return ContainerMoveOutcome::MovedFollowFailed;
                            };
                            if let Err(error) = self.writer.activate(window_id) {
                                self.report_window_error(
                                    "followed container activation refused",
                                    window_id,
                                    error.to_string(),
                                );
                                self.restore_follow_source(source_space, &source_display);
                                return ContainerMoveOutcome::MovedFollowFailed;
                            }
                        }
                        SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed => {
                            self.scheduler
                                .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                            return ContainerMoveOutcome::MovedFollowFailed;
                        }
                    }
                }
                self.sync_visible_spaces(true);
                return ContainerMoveOutcome::Moved;
            }
            if Instant::now() >= deadline {
                if observed > 0 {
                    self.scheduler
                        .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                    self.engine.ensure_space(target.space);
                    self.sync_visible_spaces(false);
                    return ContainerMoveOutcome::Partial;
                }
                return ContainerMoveOutcome::Failed;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    fn focused_container_id(&self) -> Option<ContainerId> {
        match self.engine.focus_owner() {
            FocusOwner::Tiling(node_id) => Some(ContainerId::tiling(node_id)),
            FocusOwner::Floating(window_id) => Some(ContainerId::floating(window_id)),
            FocusOwner::None => None,
        }
    }

    fn restore_follow_source(
        &mut self,
        source_space: spool_domain::SpaceId,
        source_display: &DisplayInfo,
    ) {
        match self.desktop.switch_space(source_space, &source_display.id) {
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {}
            SpaceSwitchOutcome::Unsupported | SpaceSwitchOutcome::Failed => {
                self.report_error(
                    "follow failure could not restore source Space",
                    format!(
                        "platform did not return to Space #{} on display {}",
                        source_space.0, source_display.id.0
                    ),
                );
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
            }
        }
        self.engine.ensure_space(source_space);
        self.engine.switch_space(source_space);
    }

    fn floating_frame_for_transfer(
        &mut self,
        container_id: ContainerId,
        source_display: &DisplayInfo,
        target_display: &DisplayInfo,
    ) -> Result<Option<(WindowId, Rect)>, (WindowId, String)> {
        let ContainerId::Floating(window_id) = container_id else {
            return Ok(None);
        };
        if source_display.id == target_display.id {
            return Ok(None);
        }
        let live = self
            .desktop
            .live_window(window_id)
            .map_err(|error| (window_id, error.to_string()))?
            .ok_or_else(|| (window_id, "window no longer exists".into()))?;
        let frame = live
            .frame
            .ok_or_else(|| (window_id, "floating frame is unreadable".into()))?;
        let old = source_display.visible_frame;
        let new = target_display.visible_frame;
        if old.size.width <= 0.0 || old.size.height <= 0.0 {
            return Err((window_id, "source display visibleFrame is invalid".into()));
        }
        if new.size.width <= 0.0 || new.size.height <= 0.0 {
            return Err((window_id, "target display visibleFrame is invalid".into()));
        }
        if let Some(return_frame) = self
            .floating_display_returns
            .remove(&(window_id, target_display.id.clone()))
            && spool_domain::FloatingGeometry::rects_equal(frame, return_frame.transferred_frame)
        {
            return Ok(Some((window_id, return_frame.original_frame)));
        }
        let center_x = frame.origin.x + frame.size.width / 2.0;
        let center_y = frame.origin.y + frame.size.height / 2.0;
        let rel_x = (center_x - old.origin.x) / old.size.width;
        let rel_y = (center_y - old.origin.y) / old.size.height;
        let mut x = new.origin.x + rel_x * new.size.width - frame.size.width / 2.0;
        let mut y = new.origin.y + rel_y * new.size.height - frame.size.height / 2.0;
        x = if frame.size.width >= new.size.width {
            new.origin.x
        } else {
            x.clamp(
                new.origin.x,
                new.origin.x + new.size.width - frame.size.width,
            )
        };
        y = if frame.size.height >= new.size.height {
            new.origin.y
        } else {
            y.clamp(
                new.origin.y,
                new.origin.y + new.size.height - frame.size.height,
            )
        };
        let transferred = Rect::new(x, y, frame.size.width, frame.size.height);
        if !spool_domain::FloatingGeometry::rects_equal(frame, transferred) {
            self.floating_display_returns.insert(
                (window_id, source_display.id.clone()),
                FloatingDisplayReturn {
                    transferred_frame: transferred,
                    original_frame: frame,
                },
            );
        }
        Ok(Some((window_id, transferred)))
    }

    fn focus_window_in_current_space(&mut self, window_id: WindowId) {
        let Some(view) = self.engine.current_space_view() else {
            return;
        };
        if view.floating_layer().contains(window_id) {
            self.engine.focus_floating_window(window_id);
            return;
        }
        if let Some((leaf_id, _)) = view.tree().find_leaf(window_id) {
            self.engine.set_focused_node(Some(leaf_id));
        }
    }

    fn active_window_in_container(
        &self,
        space: spool_domain::SpaceId,
        container_id: ContainerId,
    ) -> Option<WindowId> {
        match container_id {
            ContainerId::Floating(window_id) => Some(window_id),
            ContainerId::Tiling(node_id) => {
                let tree = self.engine.tree_for_space(space)?;
                let node = tree.find_node(node_id)?;
                let leaf_id = tree.descend_focused(node);
                tree.find_node(leaf_id)?.window_id()
            }
        }
    }

    fn focus_display(&self, displays: &[DisplayInfo]) -> Option<DisplayInfo> {
        let focused_spaces = match self.engine.focus_owner() {
            FocusOwner::Floating(window_id) => {
                self.desktop.spaces_of_window(window_id).ok().flatten()
            }
            FocusOwner::Tiling(node_id) => self
                .engine
                .current_space_view()
                .and_then(|view| {
                    let tree = view.tree();
                    let node = tree.find_node(node_id)?;
                    let leaf_id = tree.descend_focused(node);
                    tree.find_node(leaf_id)?.window_id()
                })
                .and_then(|window_id| self.desktop.spaces_of_window(window_id).ok().flatten()),
            FocusOwner::None => None,
        };
        focused_spaces
            .as_deref()
            .and_then(|spaces| {
                displays.iter().find(|display| {
                    display
                        .current_space
                        .is_some_and(|space| spaces.contains(&space))
                })
            })
            .or_else(|| {
                self.focus_display_id
                    .as_ref()
                    .and_then(|id| displays.iter().find(|display| &display.id == id))
            })
            .or_else(|| displays.iter().find(|display| display.is_active))
            .or_else(|| displays.first())
            .cloned()
    }

    pub(crate) fn tree_payload(&self) -> serde_json::Value {
        let displays = self.desktop.displays().unwrap_or_default();
        let spaces = self
            .engine
            .initialized_spaces()
            .into_iter()
            .map(|space| {
                let owner = displays.iter().find(|display| {
                    display
                        .spaces
                        .as_ref()
                        .is_some_and(|spaces| spaces.iter().any(|item| item.id == space))
                });
                let tree = self.engine.tree_for_space(space);
                let floating = self.engine.floating_layer_for_space(space);
                let focus_owner = self.engine.focus_owner_for_space(space);
                serde_json::json!({
                    "spaceId": space.0.to_string(),
                    "displayId": owner.map(|display| display.id.0.clone()).unwrap_or_default(),
                    "current": self.engine.current_space() == Some(space),
                    "tree": tree.and_then(|tree| tree.root()).map(|root| {
                        container_json(root, focus_owner)
                    }),
                    "floating": floating.map(|layer| layer.order().iter().map(|window_id| {
                        serde_json::json!({
                            "containerId": ContainerId::floating(*window_id).to_string(),
                            "windowId": window_id.0.to_string(),
                            "focused": focus_owner == FocusOwner::Floating(*window_id),
                        })
                    }).collect::<Vec<_>>()).unwrap_or_default(),
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({"spaces": spaces})
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_focus_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine.retile(
            &[WindowId(1), WindowId(2), WindowId(3)],
            display.visible_frame,
        );
        self.present_focus_backdrop();
        let placements = self
            .engine
            .current_space_view()
            .map(|view| split_handle_placements(view.tree(), display.visible_frame))
            .unwrap_or_default();
        if let Some(space) = self.engine.current_space() {
            self.interaction
                .update_split_handles_for_space(space, &placements);
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_floating_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine
            .retile(&[WindowId(1), WindowId(2)], display.visible_frame);
        self.engine.add_floating_window(WindowId(101));
        self.engine.add_floating_window(WindowId(102));
        self.engine.focus_floating_window(WindowId(102));
        self.present_focus_backdrop();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn set_e2e_geometry_outcomes(
        &mut self,
        outcomes: impl IntoIterator<Item = GeometryOutcome>,
    ) {
        self.e2e_geometry_outcomes = outcomes.into_iter().collect();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn disable_desktop_io_for_e2e(&mut self) {
        self.desktop_io_enabled = false;
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_windows(&mut self, window_ids: &[WindowId]) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.standins.start();
        self.pointer.start();
        if let Some(space) = self.read_active_space() {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine
            .insert_dwindle(window_ids, display.visible_frame);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_restore_probe_window_in_space(
        &mut self,
        space: spool_domain::SpaceId,
        window_id: WindowId,
    ) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.engine.ensure_space(space);
        self.engine
            .insert_into_initialized_space(space, window_id, display.visible_frame);
    }

    fn retile_and_apply(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop() {
            return;
        }
        self.sync_visible_spaces(true);
    }

    fn adopt_focus_display_candidates(
        &mut self,
        space: spool_domain::SpaceId,
        display: &DisplayInfo,
        candidates: &[spool_domain::LiveWindow],
    ) {
        for live in candidates {
            let window_id = live.id();
            self.engine.forget_from_other_spaces(window_id, space);
            self.engine
                .reconcile_live_window(live, display.visible_frame);
        }
    }

    fn focus_display_candidates(
        &self,
        display: &DisplayInfo,
        space: spool_domain::SpaceId,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        self.display_live_windows(display, Some(space), true)
    }

    fn current_managed_live_windows(
        &self,
        display: &DisplayInfo,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        self.display_live_windows(display, None, true)
    }

    fn display_live_windows(
        &self,
        display: &DisplayInfo,
        required_space: Option<spool_domain::SpaceId>,
        tolerate_window_errors: bool,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        let probe_window_ids = crate::debug_seam::system_probe_window_ids();
        let windows = self
            .desktop
            .windows(
                WindowFilterOptions::on_screen_any_window(),
                Some(&display.id),
            )
            .map_err(|error| error.to_string())?;
        let mut seen = BTreeSet::new();
        let window_ids = windows
            .into_iter()
            .filter(|window| {
                window.layer == WindowLayer::Normal
                    && probe_window_ids
                        .as_ref()
                        .is_none_or(|ids| ids.contains(&window.id))
                    && seen.insert(window.id)
            })
            .map(|window| window.id)
            .collect::<Vec<_>>();
        let mut live_windows = Vec::new();
        for (window_id, live) in self.desktop.live_windows(&window_ids) {
            let live = match live {
                Ok(Some(live)) => live,
                Ok(None) => continue,
                Err(error) if tolerate_window_errors => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            if live.window.layer != WindowLayer::Normal
                || live.is_hidden
                || live.is_minimized
                || live.is_full_screen
            {
                continue;
            }
            if let Some(space) = required_space {
                let belongs = match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) => spaces.contains(&space),
                    Ok(None) => false,
                    Err(error) if tolerate_window_errors => {
                        self.report_window_error(
                            "window Space membership unreadable",
                            window_id,
                            error.to_string(),
                        );
                        false
                    }
                    Err(error) => return Err(error.to_string()),
                };
                if !belongs {
                    continue;
                }
            }
            live_windows.push(live);
        }
        Ok(live_windows)
    }

    pub(super) fn sync_windows(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop() {
            return;
        }
        self.sync_visible_spaces(true);
    }

    fn sync_visible_spaces(&mut self, apply_layout: bool) {
        if !self.desktop_io_enabled {
            return;
        }
        let visible = match self.visible_spaces() {
            Ok(visible) => visible,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                return;
            }
        };
        if visible.is_empty() {
            self.report_error(
                "visible display Spaces unreadable",
                "no display reported a current Space".into(),
            );
            return;
        }

        let visible_space_ids = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        let mut membership_changed = false;
        for (space, display) in visible {
            self.adopt_space_if_needed(space, &display);
            match self.reconcile_membership(space, &display) {
                Ok(changed) => membership_changed |= changed,
                Err(error) => {
                    self.report_error("reconcile read failed", error);
                    continue;
                }
            }
            if apply_layout {
                self.apply_layout_for(&display);
            }
        }
        self.retain_managed_standins();
        self.interaction
            .retain_split_handle_spaces(&visible_space_ids);
        // Processing several visible Spaces temporarily changes the model's
        // current tree. Restore the active display's Space before focus
        // adoption, which may then intentionally move to the focused display.
        if let Ok(displays) = self.desktop.displays()
            && let Some(space) = displays
                .iter()
                .find(|display| display.is_active)
                .or_else(|| displays.first())
                .and_then(|display| display.current_space)
            && self.engine.current_space() != Some(space)
        {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        for step in SyncStep::steps(membership_changed) {
            if step == SyncStep::FocusCheck {
                self.check_and_update_focus();
            }
        }
        // Multi-display reconciliation temporarily visits every visible
        // Space. Restore the active Space's transient interaction windows only
        // after that traversal and focus adoption are complete.
        self.present_current_interaction();
    }

    fn visible_spaces(&self) -> Result<Vec<(spool_domain::SpaceId, DisplayInfo)>, String> {
        let displays = self.desktop.displays().map_err(|error| error.to_string())?;
        let mut by_space: BTreeMap<spool_domain::SpaceId, DisplayInfo> = BTreeMap::new();
        for display in displays {
            let Some(space) = display.current_space else {
                continue;
            };
            match by_space.get(&space) {
                Some(existing) if existing.is_active || !display.is_active => {}
                _ => {
                    by_space.insert(space, display);
                }
            }
        }
        if by_space.is_empty()
            && let Some(space) = self.read_active_space()
            && let Some(display) = self.target_display()
        {
            by_space.insert(space, display);
        }
        Ok(by_space.into_iter().collect())
    }

    fn target_display(&self) -> Option<DisplayInfo> {
        match self.desktop.displays() {
            Ok(displays) => {
                let current_space = self.engine.current_space();
                let target = current_space
                    .and_then(|space| {
                        displays
                            .iter()
                            .find(|display| display.current_space == Some(space))
                    })
                    .or_else(|| displays.iter().find(|display| display.is_active))
                    .or_else(|| displays.first())
                    .cloned();
                if target.is_none() {
                    self.report_error(
                        "active display unreadable",
                        "display inventory was empty".into(),
                    );
                }
                target
            }
            Err(error) => {
                self.report_error("active display unreadable", error.to_string());
                None
            }
        }
    }

    fn read_active_space(&self) -> Option<spool_domain::SpaceId> {
        match self.desktop.active_space() {
            Ok(Some(space)) => Some(space),
            Ok(None) => {
                self.report_error(
                    "active Space unreadable",
                    "the active Space reader returned no Space".into(),
                );
                None
            }
            Err(error) => {
                self.report_error("active Space unreadable", error.to_string());
                None
            }
        }
    }

    fn adopt_space_if_needed(
        &mut self,
        active_space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) {
        // Stand-ins are transient windows tied to their own Space. Keep them
        // alive while switching so returning to a Space can reuse them; only
        // actual removal from the managed roster dismisses a stand-in.
        if self.engine.current_space() != Some(active_space) {
            self.engine.ensure_space(active_space);
            self.engine.switch_space(active_space);
            self.report_state_transition("space changed", "space", active_space.0.to_string());
        }

        if self
            .engine
            .tree_for_space(active_space)
            .is_some_and(|tree| !tree.all_window_ids().is_empty())
        {
            return;
        }
        let live_windows = match self.current_managed_live_windows(display) {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("first visit to Space unreadable", error);
                return;
            }
        };
        for live in live_windows {
            let window_id = live.id();
            self.engine
                .forget_from_other_spaces(window_id, active_space);
            self.engine
                .reconcile_live_window(&live, display.visible_frame);
        }
    }

    fn reconcile_membership(
        &mut self,
        current_space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) -> Result<bool, String> {
        let current_windows = self.current_managed_live_windows(display)?;
        let current_ids = current_windows
            .iter()
            .map(spool_domain::LiveWindow::id)
            .collect::<BTreeSet<_>>();
        let probe_window_ids = crate::debug_seam::system_probe_window_ids();
        let all_open = self
            .desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|window| {
                probe_window_ids
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&window.id))
            })
            .collect::<Vec<_>>();
        let all_open_ids = all_open
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<_>>();

        let managed_before = self
            .engine
            .current_space()
            .map(|space| self.engine.window_ids_for_space(space))
            .unwrap_or_default()
            .into_iter()
            .collect::<BTreeSet<_>>();
        let mut changed = false;

        for live in &current_windows {
            let window_id = live.id();
            for space in self.engine.initialized_spaces() {
                if space != current_space
                    && self
                        .engine
                        .tree_for_space(space)
                        .is_some_and(|tree| tree.find_leaf(window_id).is_some())
                {
                    self.engine.remove_from_space(space, window_id);
                    changed = true;
                }
            }
            self.engine
                .reconcile_live_window(live, display.visible_frame);
        }
        changed |= current_ids.difference(&managed_before).next().is_some();

        let missing = managed_before
            .difference(&current_ids)
            .copied()
            .collect::<Vec<_>>();
        let mut readable_missing = Vec::new();
        for window_id in missing {
            if !all_open_ids.contains(&window_id) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Fault,
                    "window in tree is no longer open",
                    fields,
                    BTreeMap::new(),
                ));
                self.remove_from_current_space(window_id);
                changed = true;
                continue;
            }
            readable_missing.push(window_id);
        }
        let mut missing_live = self
            .desktop
            .live_windows(&readable_missing)
            .into_iter()
            .collect::<HashMap<_, _>>();
        for window_id in readable_missing {
            let live = match missing_live.remove(&window_id) {
                Some(Ok(live)) => live,
                Some(Err(error)) => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
                None => continue,
            };
            let Some(live) = live else {
                continue;
            };
            if live.is_hidden || live.is_minimized || live.is_full_screen {
                self.remove_from_current_space(window_id);
                changed = true;
                continue;
            }

            match self.desktop.spaces_of_window(window_id) {
                Ok(Some(spaces)) if !spaces.is_empty() && spaces.contains(&current_space) => {}
                Ok(Some(spaces)) => {
                    let was_floating = self.engine.is_floating_container(window_id);
                    self.remove_from_current_space(window_id);
                    changed = true;
                    if !live.is_hidden
                        && !live.is_minimized
                        && !live.is_full_screen
                        && let Some(target_space) = spaces.first().copied()
                    {
                        if was_floating {
                            self.engine
                                .insert_floating_into_initialized_space(target_space, window_id);
                        } else {
                            self.engine.insert_into_initialized_space(
                                target_space,
                                window_id,
                                display.visible_frame,
                            );
                        }
                    }
                }
                Ok(None) => {
                    self.remove_from_current_space(window_id);
                    changed = true;
                }
                Err(error) => {
                    self.report_window_error(
                        "window Space membership unreadable",
                        window_id,
                        error.to_string(),
                    );
                }
            }
        }

        // Closed windows leave every parked Space tree; a window whose Space
        // read fails is retained and diagnosed rather than treated as empty.
        let initialized_spaces_now = self.engine.initialized_spaces();
        for space in initialized_spaces_now.iter().copied() {
            let ids = self.engine.window_ids_for_space(space);
            for window_id in ids {
                if !all_open_ids.contains(&window_id) {
                    self.engine.remove_from_space(space, window_id);
                    changed |= space == current_space;
                    continue;
                }
                match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) if spaces.contains(&space) => {}
                    Ok(Some(spaces)) => {
                        let was_floating = self.engine.is_floating_container(window_id);
                        self.engine.remove_from_space(space, window_id);
                        changed |= space == current_space;
                        if was_floating
                            && let Some(target_space) = spaces
                                .iter()
                                .copied()
                                .find(|candidate| initialized_spaces_now.contains(candidate))
                        {
                            self.engine
                                .insert_floating_into_initialized_space(target_space, window_id);
                        }
                    }
                    Ok(None) => {
                        self.engine.remove_from_space(space, window_id);
                        changed |= space == current_space;
                    }
                    Err(error) => {
                        self.report_window_error(
                            "window Space membership unreadable",
                            window_id,
                            error.to_string(),
                        );
                    }
                }
            }
        }

        // Global membership reconcile also catches windows that appeared or
        // moved into an already-initialized but currently invisible Space.
        // It only mutates the retained tree; layouts for invisible Spaces are
        // intentionally deferred until that Space becomes visible.
        let initialized = self.engine.initialized_spaces();
        if !initialized.is_empty() {
            let displays = self.desktop.displays().unwrap_or_default();
            let all_open_ids_for_read = all_open.iter().map(|window| window.id).collect::<Vec<_>>();
            let all_open_live = self
                .desktop
                .live_windows(&all_open_ids_for_read)
                .into_iter()
                .filter_map(|(window_id, result)| {
                    result.ok().flatten().map(|live| (window_id, live))
                })
                .collect::<HashMap<_, _>>();
            for window in &all_open {
                let Some(live) = all_open_live.get(&window.id) else {
                    continue;
                };
                if live.is_hidden || live.is_minimized || live.is_full_screen {
                    continue;
                }
                let standard = live
                    .subrole
                    .as_deref()
                    .is_some_and(|subrole| subrole.ends_with("StandardWindow"));
                if !standard || !live.is_resizable {
                    continue;
                }
                let Ok(Some(spaces)) = self.desktop.spaces_of_window(window.id) else {
                    continue;
                };
                for target_space in spaces
                    .into_iter()
                    .filter(|space| initialized.contains(space))
                {
                    if self
                        .engine
                        .contains_window_in_space(target_space, window.id)
                    {
                        continue;
                    }
                    if self.engine.is_floating_container(window.id) {
                        self.engine
                            .insert_floating_into_initialized_space(target_space, window.id);
                        continue;
                    }
                    let bounds = displays
                        .iter()
                        .find(|candidate| {
                            candidate.spaces.as_ref().is_some_and(|spaces| {
                                spaces.iter().any(|space| space.id == target_space)
                            })
                        })
                        .map(|candidate| candidate.visible_frame)
                        .unwrap_or(display.visible_frame);
                    if self
                        .engine
                        .insert_into_initialized_space(target_space, window.id, bounds)
                    {
                        changed |= target_space == current_space;
                    }
                }
            }
        }

        let managed_ids = self.engine.managed_window_ids();
        self.observe_managed_applications(&managed_ids);
        Ok(changed)
    }

    fn observe_managed_applications(&mut self, window_ids: &[WindowId]) {
        let mut seen = BTreeSet::new();
        let mut pids = Vec::new();
        for window_id in window_ids {
            let Ok(Some(live)) = self.desktop.live_window(*window_id) else {
                continue;
            };
            if seen.insert(live.window.pid) {
                pids.push(live.window.pid);
            }
        }
        self.managed_processes = pids.clone();
        for failure in self.observer.observe_applications(&pids) {
            self.report_observation_failure(&failure);
        }
    }

    fn apply_current_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_layout_for(&display);
    }

    fn apply_interactive_layout(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.apply_interactive_layout_for(&display);
    }

    fn apply_interactive_layout_for(&mut self, display: &DisplayInfo) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        let writer = InteractiveWindowWriter(&self.writer);
        let report = self.engine.apply_interactive_layout(
            display.visible_frame,
            &writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        let suppress_until = Instant::now() + LAYOUT_GEOMETRY_ECHO_WINDOW;
        for window_id in report.written_windows {
            self.layout_geometry_echoes
                .insert(window_id, suppress_until);
        }
        self.present_current_interaction();
    }

    fn apply_layout_for(&mut self, display: &DisplayInfo) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        let report = self.engine.apply_layout(
            display.visible_frame,
            &self.desktop,
            &self.writer,
            &self.desktop_diagnostics,
            self.standins.as_mut(),
        );
        let suppress_until = Instant::now() + LAYOUT_GEOMETRY_ECHO_WINDOW;
        for window_id in report.written_windows {
            self.layout_geometry_echoes
                .insert(window_id, suppress_until);
        }
        self.present_current_interaction();
    }

    fn present_current_interaction(&mut self) {
        let space = self.engine.current_space();
        let display = space.and_then(|space| {
            self.desktop.displays().ok().and_then(|displays| {
                displays
                    .iter()
                    .find(|display| display.current_space == Some(space))
                    .or_else(|| {
                        displays.iter().find(|display| {
                            display.spaces.as_ref().is_some_and(|spaces| {
                                spaces.iter().any(|candidate| candidate.id == space)
                            })
                        })
                    })
                    .cloned()
            })
        });
        if let (Some(space), Some(display)) = (space, display) {
            let placements = self
                .engine
                .current_space_view()
                .map(|view| split_handle_placements(view.tree(), display.visible_frame))
                .unwrap_or_default();
            self.interaction
                .update_split_handles_for_space(space, &placements);
        }
        self.present_focus_backdrop();
    }

    fn check_and_update_focus(&mut self) {
        if !self.desktop_io_enabled {
            return;
        }
        let Ok(Some(focused)) = self.desktop.focused_window() else {
            self.present_focus_backdrop();
            return;
        };
        if let Some((suppressed_window, suppressed_pointer)) = self.suppressed_system_focus {
            let pointer_unchanged = self
                .desktop
                .pointer_location()
                .is_ok_and(|pointer| pointer == suppressed_pointer);
            if suppressed_window == focused.id() && pointer_unchanged {
                if let Ok(displays) = self.desktop.displays()
                    && let Some(space) = self
                        .focus_display_id
                        .as_ref()
                        .and_then(|id| displays.iter().find(|display| &display.id == id))
                        .and_then(|display| display.current_space)
                {
                    self.engine.ensure_space(space);
                    self.engine.switch_space(space);
                }
                self.present_focus_backdrop();
                return;
            }
        }
        self.suppressed_system_focus = None;
        let floating_focused = self
            .engine
            .current_space_view()
            .is_some_and(|view| view.floating_layer().contains(focused.id()));
        if floating_focused {
            self.engine.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_focus_backdrop();
            return;
        }
        let owner = self.engine.focus_owner();
        if let FocusOwner::Tiling(node_id) = owner
            && let Some(node) = self
                .engine
                .current_space_view()
                .and_then(|view| view.tree().find_node(node_id))
            && node.is_split()
            && node
                .all_leaves()
                .iter()
                .any(|(_, window_id)| *window_id == focused.id())
        {
            self.present_focus_backdrop();
            return;
        }
        // KnownSpaces answers which Known Space owns the focused window, so no
        // per-Space Tree scan has to guess it.
        let Some(space) = self.engine.window_space(focused.id()) else {
            self.present_focus_backdrop();
            return;
        };
        let Some(leaf_id) = self
            .engine
            .tree_for_space(space)
            .and_then(|tree| tree.find_leaf(focused.id()))
            .map(|(leaf_id, _)| leaf_id)
        else {
            self.present_focus_backdrop();
            return;
        };
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_display_id = Some(display.id.clone());
        }
        if self.engine.current_space() != Some(space) {
            self.engine.ensure_space(space);
            self.engine.switch_space(space);
        }
        self.engine.set_focused_node(Some(leaf_id));
        self.present_focus_backdrop();
    }

    fn try_activate_focused_container(
        &self,
        space: spool_domain::SpaceId,
        failure_message: &str,
    ) -> Result<bool, ()> {
        let Some(window_id) = self
            .focused_container_id()
            .and_then(|container_id| self.active_window_in_container(space, container_id))
        else {
            return Ok(false);
        };
        self.writer.activate(window_id).map_err(|error| {
            self.report_window_error(failure_message, window_id, error.to_string());
        })?;
        Ok(true)
    }

    fn activate_window(&self, window_id: WindowId) {
        if let Err(error) = self.writer.activate(window_id) {
            self.report_window_error("focus activation refused", window_id, error.to_string());
        }
    }

    fn raise_floating_windows(&self) {
        let order = self
            .engine
            .current_space_view()
            .map(|view| view.floating_layer().raise_sequence().to_vec())
            .unwrap_or_default();
        for window_id in order {
            if let Err(error) = self.writer.raise(window_id) {
                self.report_window_error(
                    "floating window raise refused",
                    window_id,
                    error.to_string(),
                );
            }
        }
    }

    fn remove_from_current_space(&mut self, window_id: WindowId) {
        self.engine.remove_window(window_id);
    }

    fn present_focus_backdrop(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            self.backdrop.present(None, None);
            return;
        }
        let Some(display) = self.target_display() else {
            self.backdrop.present(None, None);
            return;
        };
        let Some(view) = self.engine.current_space_view() else {
            self.backdrop.present(None, None);
            return;
        };
        let Some(placement) = FocusBackdropPlacement::for_tree(
            view.tree(),
            view.focus_owner(),
            true,
            display.visible_frame,
        ) else {
            self.backdrop.present(None, None);
            return;
        };
        if let Some(node) = view.tree().find_node(placement.node_id)
            && let Some(window_id) = node
                .window_id()
                .or_else(|| node.all_leaves().first().map(|(_, window_id)| *window_id))
            && let Ok(Some(window)) = self.desktop.live_window(window_id)
        {
            let covers_screen = node.is_leaf()
                && window.frame.is_some_and(|frame| {
                    frame.size.width >= display.visible_frame.size.width - 10.0
                        && frame.size.height >= display.visible_frame.size.height - 10.0
                });
            if window.is_full_screen || covers_screen {
                self.backdrop.present(None, None);
                return;
            }
        }
        self.backdrop
            .present(self.engine.current_space(), Some(placement));
    }

    pub(crate) fn poll_session_window_set(&mut self) {
        if !self.desktop_io_enabled {
            return;
        }
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        else {
            return;
        };
        let snapshot = windows
            .into_iter()
            .filter(|window| window.layer == WindowLayer::Normal)
            .map(|window| (window.id, window.is_on_screen))
            .collect::<BTreeSet<_>>();
        if self.session_window_set.as_ref() != Some(&snapshot) {
            self.session_window_set = Some(snapshot);
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::SessionWindowSetChanged);
        }
    }

    fn poll_session_window_set_if_due(&mut self) {
        let now = Instant::now();
        let due = self
            .last_session_poll
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1));
        if due {
            self.last_session_poll = Some(now);
            self.poll_session_window_set();
        }
    }

    fn retain_managed_standins(&mut self) {
        let keep = self
            .engine
            .managed_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.standins.retain_presented(&keep);
    }

    fn report_observation_failure(&self, failure: &WindowObservationFailure) {
        let mut fields = BTreeMap::new();
        fields.insert("pid".into(), failure.pid.0.to_string());
        fields.insert("reason".into(), failure.reason.clone());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "window observation could not be established",
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_window_error(&self, message: &str, window_id: WindowId, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_state_transition(&self, message: &str, key: &str, value: String) {
        let mut fields = BTreeMap::new();
        fields.insert(key.into(), value);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_error(&self, message: &str, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}

fn container_json(
    node: &spool_domain::ContainerNode,
    focus_owner: FocusOwner,
) -> serde_json::Value {
    let container_id = ContainerId::tiling(node.id()).to_string();
    let focused = focus_owner == FocusOwner::Tiling(node.id());
    match node {
        spool_domain::ContainerNode::Leaf { window_id, .. } => serde_json::json!({
            "containerId": container_id,
            "kind": "leaf",
            "windowId": window_id.0.to_string(),
            "focused": focused,
        }),
        spool_domain::ContainerNode::Split {
            orientation,
            children,
            ratios,
            ..
        } => serde_json::json!({
            "containerId": container_id,
            "kind": "split",
            "orientation": match orientation {
                spool_domain::SplitOrientation::Horizontal => "horizontal",
                spool_domain::SplitOrientation::Vertical => "vertical",
            },
            "ratios": ratios,
            "focused": focused,
            "children": children.iter().map(|child| {
                container_json(child, focus_owner)
            }).collect::<Vec<_>>(),
        }),
    }
}

#[cfg(test)]
pub(super) fn container_move_settle_timeout() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
pub(super) fn container_move_settle_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(2)
}

#[cfg(test)]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    spool_domain::RESTORE_SETTLE
}
