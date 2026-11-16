use crate::standin_host::EngineStandIns;
use serde_json::{Value, json};
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayInfo, DragGesture,
    DragSource, EngineCommand, EngineCommandResult, EngineState, FloatingGeometry,
    FocusBackdropPlacement, FocusBackdropPresenting, FocusDirection, FocusOwner, GeometryOutcome,
    InteractionPresenting, LayoutConfig, ManualReconcileOutcome, PointerCursor, PointerEvent,
    PointerReading, ProcessId, ReconcileGate, ReconcileScheduler, Rect, RescueOutcome,
    RestoreService, SharedDragGate, SplitHandleDrag, SyncStep, SystemEvent, SystemEventObserving,
    WindowFactChange, WindowFilterOptions, WindowId, WindowObservationFailure, WindowObserving,
    WindowReading, WindowWriting, apply_layout, container_under, split_handle_at,
    split_handle_placements, tiled_window_in_layer_order,
};
#[cfg(debug_assertions)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "engine-v1";

pub(crate) struct EngineUiPorts {
    standins: Box<dyn EngineStandIns>,
    backdrop: Box<dyn FocusBackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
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
    D: WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    engine: EngineState,
    desktop: D,
    writer: W,
    diagnostics: G,
    observer: Box<dyn WindowObserving>,
    events: Box<dyn SystemEventObserving>,
    standins: Box<dyn EngineStandIns>,
    scheduler: ReconcileScheduler,
    managed_processes: Vec<ProcessId>,
    backdrop: Box<dyn FocusBackdropPresenting>,
    interaction: Box<dyn InteractionPresenting>,
    drag: Option<DragGesture>,
    drag_gate: SharedDragGate,
    split_handle_drag: SplitHandleDrag,
    desktop_io_enabled: bool,
    floating_geometry_settling: bool,
    #[cfg(debug_assertions)]
    e2e_geometry_outcomes: VecDeque<GeometryOutcome>,
    restore_outcome: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShutdownReport {
    pub unrestored: usize,
    pub restore_executed: bool,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn new(
        config: LayoutConfig,
        desktop: D,
        writer: W,
        diagnostics: G,
        observer: Box<dyn WindowObserving>,
        events: Box<dyn SystemEventObserving>,
        ui: EngineUiPorts,
    ) -> Self {
        Self {
            engine: EngineState::new(config),
            desktop,
            writer,
            diagnostics,
            observer,
            events,
            standins: ui.standins,
            scheduler: ReconcileScheduler::new(),
            managed_processes: Vec::new(),
            backdrop: ui.backdrop,
            interaction: ui.interaction,
            drag: None,
            drag_gate: SharedDragGate::default(),
            split_handle_drag: SplitHandleDrag::default(),
            desktop_io_enabled: true,
            floating_geometry_settling: false,
            #[cfg(debug_assertions)]
            e2e_geometry_outcomes: VecDeque::new(),
            restore_outcome: None,
        }
    }

    pub(crate) fn start(&mut self) {
        self.standins.start();
        if let Err(error) = self.events.start() {
            self.report_error("system event observation unavailable", error);
        }
        for failure in self.observer.start() {
            self.report_observation_failure(&failure);
        }
        let _ = self.rescue();
        self.retile_and_apply();
    }

    pub(crate) fn rescue(&mut self) -> RescueOutcome {
        if !self.desktop_io_enabled {
            return RescueOutcome::new(0, 0, 0, 0);
        }
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.diagnostics,
        )
        .with_policy(spool_domain::RESTORE_ATTEMPTS, restore_settle_delay())
        .orphan_rescue(|window_id| {
            self.engine
                .model()
                .layout_memory
                .parks_real_window(window_id)
        })
    }

    pub(crate) fn graceful_restore(&mut self) -> usize {
        if !self.desktop_io_enabled {
            return 0;
        }
        let managed = self.engine.model().all_managed_window_ids();
        let parked = self.engine.model().layout_memory.parked_window_ids();
        RestoreService::new(
            &self.desktop,
            &self.desktop,
            &self.writer,
            &self.diagnostics,
        )
        .with_policy(spool_domain::RESTORE_ATTEMPTS, restore_settle_delay())
        .graceful_restore(&managed, &parked)
    }

    /// Stops re-entrant observation, restores exactly once, and dismisses all
    /// Spool-owned visual surfaces. Both RPC quit and process signals call this
    /// same method.
    pub(crate) fn shutdown(&mut self) -> ShutdownReport {
        if let Some(unrestored) = self.restore_outcome {
            return ShutdownReport {
                unrestored,
                restore_executed: false,
            };
        }

        self.cancel_all_pointer_interactions();
        self.observer.stop();
        self.events.stop();
        self.standins.stop();
        let unrestored = self.graceful_restore();
        if unrestored > 0 {
            let mut fields = BTreeMap::new();
            fields.insert(
                "reason".into(),
                format!("{unrestored} window(s) stayed offscreen"),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
                "graceful restore incomplete",
                fields,
                BTreeMap::new(),
            ));
        }
        self.backdrop.present(None);
        self.standins.dismiss_all();
        self.restore_outcome = Some(unrestored);
        ShutdownReport {
            unrestored,
            restore_executed: true,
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
                    owner: self.engine.model().focus_owner(),
                    focused_window: self.engine.focused_window_id(),
                    changed: false,
                },
                EngineCommand::Swap(_) | EngineCommand::SwapWindows { .. } => {
                    EngineCommandResult::Swapped { windows: None }
                }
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
                self.engine.model_mut().layout_memory.clear();
                self.standins.dismiss_all();
                self.backdrop.present(None);
                self.cancel_all_pointer_interactions();
            }
            EngineCommandResult::ToggledFloating { layer: Some(_) } => {
                self.apply_current_layout();
                self.retain_current_standins();
                if let Some(window_id) = self.focused_window_id() {
                    self.activate_window(window_id);
                }
                if self.engine.model().focus_owner().is_floating() {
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
            EngineCommandResult::Swapped { .. } => self.apply_current_layout(),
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
        let window_id = self.engine.model().focus_owner().floating_window_id()?;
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
            self.diagnostics.report(DiagnosticEvent::new(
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

    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
        if let WindowFactChange::Vanished(window_id) = change {
            self.cancel_drag_for_window(window_id);
        }
        self.scheduler.mark_dirty(change.dirty_reason());
    }

    pub(crate) fn on_system_event(&mut self, event: SystemEvent) {
        if let SystemEvent::ApplicationTerminated(pid) = event {
            self.observer.remove_application(pid);
        }
        self.scheduler.mark_dirty(event.dirty_reason());
    }

    pub(crate) fn on_tick(&mut self) {
        self.standins.drain_events();
        if self.scheduler.take_for_tick().is_some() {
            self.sync_windows();
        }
    }

    pub(crate) fn on_pointer_event(&mut self, event: PointerEvent) {
        if !self.desktop_io_enabled || !self.engine.tiling_enabled() {
            return;
        }
        match event {
            PointerEvent::MouseDown { modifiers, .. } => {
                self.begin_pointer_interaction(modifiers);
            }
            PointerEvent::MouseMoved { .. } => self.refresh_pointer_cursor(),
            PointerEvent::MouseDragged { .. } => self.update_pointer_drag(),
            PointerEvent::MouseUp { .. } => self.end_pointer_interaction(),
        }
    }

    fn begin_pointer_interaction(&mut self, modifiers: spool_domain::KeyModifiers) {
        let Some(point) = self.pointer_location() else {
            return;
        };
        let placements = self.current_split_handle_placements();
        if self.split_handle_drag.begin(point, &placements) {
            self.scheduler.set_gate(ReconcileGate::Dragging, false);
            self.refresh_pointer_cursor();
            return;
        }

        let standin = self
            .standins
            .stand_in_at(point)
            .filter(|window_id| self.engine.model().tree.find_leaf(*window_id).is_some());
        let source_kind = if standin.is_some() {
            DragSource::StandIn
        } else {
            DragSource::Real
        };
        let source_window = standin.or_else(|| {
            let order = self.desktop.window_ids_at(point).unwrap_or_default();
            tiled_window_in_layer_order(&order, &self.engine.model().tree)
        });
        let gesture = DragGesture::begin(source_kind, source_window, modifiers);
        self.drag = Some(gesture);
        self.drag_gate.begin(source_kind);
        self.scheduler.set_gate(ReconcileGate::Dragging, false);
        self.update_drag_preview(point);
    }

    fn update_pointer_drag(&mut self) {
        let Some(point) = self.pointer_location() else {
            return;
        };
        if self.split_handle_drag.is_active() {
            if let Some(change) = self.split_handle_drag.drag(point) {
                let min_size = self.engine.model().tree.config.min_container_size;
                self.engine.model_mut().tree.adjust_ratio(
                    change.split_id,
                    change.left_child_index,
                    change.delta,
                    min_size,
                    change.parent_rect,
                );
                self.apply_current_layout();
            }
        } else {
            self.update_drag_preview(point);
        }
        self.refresh_pointer_cursor();
    }

    fn end_pointer_interaction(&mut self) {
        let Some(point) = self.pointer_location() else {
            self.cancel_all_pointer_interactions();
            return;
        };
        if self.split_handle_drag.end() {
            self.scheduler.set_gate(ReconcileGate::Dragging, true);
            self.refresh_pointer_cursor();
            return;
        }

        let Some(gesture) = self.drag.take() else {
            return;
        };
        let target = gesture.source_window().and_then(|source| {
            let display = self.target_display()?;
            container_under(
                &self.engine.model().tree,
                point,
                source,
                display.frame,
                display.visible_frame,
            )
        });
        let swapped = gesture.is_armed()
            && target.is_some_and(|hit| {
                gesture.source_window().is_some_and(|source| {
                    self.engine
                        .model_mut()
                        .tree
                        .swap_windows(source, hit.window_id)
                })
            });

        self.drag_gate.end(gesture.source());
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
        self.interaction.present_drag_target(None);
        if swapped {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::ManualReconcile);
        }
        self.refresh_pointer_cursor();
    }

    fn update_drag_preview(&mut self, point: spool_domain::Point) {
        let Some(gesture) = self.drag else {
            return;
        };
        let Some(source) = gesture.source_window().filter(|_| gesture.is_armed()) else {
            self.interaction.present_drag_target(None);
            return;
        };
        let Some(display) = self.target_display() else {
            self.interaction.present_drag_target(None);
            return;
        };
        let target = container_under(
            &self.engine.model().tree,
            point,
            source,
            display.frame,
            display.visible_frame,
        );
        self.interaction
            .present_drag_target(target.map(|hit| hit.rect));
    }

    fn refresh_pointer_cursor(&mut self) {
        let cursor = self
            .split_handle_drag
            .cursor()
            .or_else(|| {
                let point = self.pointer_location()?;
                split_handle_at(point, &self.current_split_handle_placements())
                    .map(PointerCursor::for_handle)
            })
            .unwrap_or(PointerCursor::Arrow);
        self.interaction.set_cursor(cursor);
    }

    fn current_split_handle_placements(&self) -> Vec<spool_domain::SplitHandlePlacement> {
        let Some(display) = self.target_display() else {
            return Vec::new();
        };
        split_handle_placements(&self.engine.model().tree, display.visible_frame)
    }

    fn pointer_location(&self) -> Option<spool_domain::Point> {
        match self.desktop.pointer_location() {
            Ok(point) => Some(point),
            Err(error) => {
                self.report_error("pointer location unreadable", error.to_string());
                None
            }
        }
    }

    fn cancel_drag_for_window(&mut self, window_id: WindowId) {
        let Some(gesture) = self.drag else {
            return;
        };
        if gesture.source_window() != Some(window_id) {
            return;
        }
        self.drag = None;
        self.drag_gate.end(gesture.source());
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
        self.interaction.present_drag_target(None);
    }

    fn cancel_all_pointer_interactions(&mut self) {
        self.drag = None;
        self.drag_gate = SharedDragGate::default();
        self.split_handle_drag.end();
        self.scheduler.set_gate(ReconcileGate::Dragging, true);
        self.interaction.present_drag_target(None);
        self.interaction.update_split_handles(&[]);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }

    pub(crate) fn request_reconcile(&mut self) -> ManualReconcileOutcome {
        let outcome = self.scheduler.request_manual(self.is_enabled());
        if outcome == ManualReconcileOutcome::Ran {
            self.engine
                .model_mut()
                .layout_memory
                .retry_all_unconfirmed();
            self.sync_windows();
        }
        outcome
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
        self.engine.model().tree.all_window_ids().len()
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        self.engine.model().floating_layer().len()
    }

    #[cfg(test)]
    pub(crate) fn floating_order(&self) -> Vec<WindowId> {
        self.engine.model().floating_layer().order().to_vec()
    }

    pub(crate) fn focused_window_id(&self) -> Option<WindowId> {
        self.engine.focused_window_id()
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_focus_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
        self.engine.retile(
            &[WindowId(1), WindowId(2), WindowId(3)],
            display.visible_frame,
        );
        self.present_focus_backdrop();
        let placements = split_handle_placements(&self.engine.model().tree, display.visible_frame);
        self.interaction.update_split_handles(&placements);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn seed_floating_tree_for_e2e(&mut self) {
        let Some(display) = self.target_display() else {
            return;
        };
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
        if let Some(space) = self.read_active_space() {
            self.engine.switch_space(space);
        }
        self.engine
            .model_mut()
            .tree
            .insert_dwindle(window_ids, display.visible_frame);
        self.engine.model_mut().synchronize_focus_from_tree();
    }

    fn retile_and_apply(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        if e2e_empty_desktop() {
            return;
        }
        let Some(display) = self.target_display() else {
            return;
        };
        let Some(active_space) = self.read_active_space() else {
            return;
        };
        self.engine.switch_space(active_space);
        let live_windows = match self.current_managed_live_windows(&display) {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("current Space windows unreadable", error);
                return;
            }
        };
        let mut window_ids = Vec::new();
        for live in live_windows {
            let window_id = live.id();
            self.engine
                .forget_from_other_spaces(window_id, active_space);
            self.engine
                .reconcile_live_window(&live, display.visible_frame);
            window_ids.push(window_id);
        }
        self.observe_managed_applications(&window_ids);
        self.retain_current_standins();
        self.apply_layout_for(&display);
    }

    fn current_managed_live_windows(
        &self,
        display: &DisplayInfo,
    ) -> Result<Vec<spool_domain::LiveWindow>, String> {
        let windows = self
            .desktop
            .windows(
                WindowFilterOptions::on_screen_any_window(),
                Some(&display.id),
            )
            .map_err(|error| error.to_string())?;
        let mut seen = BTreeSet::new();
        let mut live_windows = Vec::new();
        for window in windows {
            if !seen.insert(window.id) {
                continue;
            }
            let Some(live) = self
                .desktop
                .live_window(window.id)
                .map_err(|error| error.to_string())?
            else {
                continue;
            };
            if live.is_hidden || live.is_minimized || live.is_full_screen {
                continue;
            }
            live_windows.push(live);
        }
        Ok(live_windows)
    }

    fn sync_windows(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        if e2e_empty_desktop() {
            return;
        }
        let Some(display) = self.target_display() else {
            return;
        };
        let Some(active_space) = self.read_active_space() else {
            return;
        };
        self.adopt_space_if_needed(active_space, &display);
        let membership_changed = match self.reconcile_membership(active_space, &display) {
            Ok(changed) => changed,
            Err(error) => {
                self.report_error("reconcile read failed", error);
                return;
            }
        };
        self.retain_current_standins();
        for step in SyncStep::steps(membership_changed) {
            match step {
                SyncStep::Layout => self.apply_layout_for(&display),
                SyncStep::FocusCheck => self.check_and_update_focus(),
            }
        }
    }

    fn target_display(&self) -> Option<DisplayInfo> {
        match self.desktop.displays() {
            Ok(displays) => {
                let target = displays
                    .iter()
                    .find(|display| display.is_active)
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
        if self.engine.current_space() == Some(active_space) {
            return;
        }
        // Old-Space stand-ins must die before the new tree is adopted. Otherwise
        // the first layout of the new Space can reuse their old geometry/content.
        self.standins.dismiss_all();
        self.engine.switch_space(active_space);
        self.report_state_transition("space changed", "space", active_space.0.to_string());

        if !self.engine.model().tree.all_window_ids().is_empty() {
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
        let all_open = self
            .desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| error.to_string())?;
        let all_open_ids = all_open
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<_>>();

        let mut managed_before = self
            .engine
            .model()
            .tree
            .all_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        managed_before.extend(self.engine.model().floating_layer().order().iter().copied());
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

            let live = match self.desktop.live_window(window_id) {
                Ok(live) => live,
                Err(error) => {
                    self.report_window_error(
                        "window fact unreadable",
                        window_id,
                        error.to_string(),
                    );
                    continue;
                }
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
                    self.remove_from_current_space(window_id);
                    changed = true;
                    if !live.is_hidden
                        && !live.is_minimized
                        && !live.is_full_screen
                        && let Some(target_space) = spaces.first().copied()
                    {
                        self.engine.insert_into_initialized_space(
                            target_space,
                            window_id,
                            display.visible_frame,
                        );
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
        for space in self.engine.initialized_spaces() {
            let Some(tree) = self.engine.tree_for_space(space) else {
                continue;
            };
            let ids = tree.all_window_ids();
            for window_id in ids {
                if !all_open_ids.contains(&window_id) {
                    self.engine.remove_from_space(space, window_id);
                    changed |= space == current_space;
                    continue;
                }
                match self.desktop.spaces_of_window(window_id) {
                    Ok(Some(spaces)) if spaces.contains(&space) => {}
                    Ok(Some(_)) => {
                        self.engine.remove_from_space(space, window_id);
                        changed |= space == current_space;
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

        let mut managed_ids = self
            .engine
            .model()
            .tree
            .all_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        managed_ids.extend(self.engine.model().floating_layer().order().iter().copied());
        self.observe_managed_applications(&managed_ids.into_iter().collect::<Vec<_>>());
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

    fn apply_layout_for(&mut self, display: &DisplayInfo) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled {
            return;
        }
        {
            let model = self.engine.model_mut();
            let _ = apply_layout(
                &model.tree,
                display.visible_frame,
                &self.desktop,
                &self.writer,
                &self.diagnostics,
                self.standins.as_mut(),
                &mut model.layout_memory,
            );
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
        if self.engine.model().floating_layer().contains(focused.id()) {
            self.engine.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_focus_backdrop();
            return;
        }
        let owner = self.engine.model().focus_owner();
        if let FocusOwner::Tiling(node_id) = owner
            && let Some(node) = self.engine.model().tree.find_node(node_id)
            && node.is_split()
            && node
                .all_leaves()
                .iter()
                .any(|(_, window_id)| *window_id == focused.id())
        {
            self.present_focus_backdrop();
            return;
        }
        let Some((leaf_id, _)) = self.engine.model().tree.find_leaf(focused.id()) else {
            self.present_focus_backdrop();
            return;
        };
        self.engine.model_mut().tree.set_focused_node(Some(leaf_id));
        self.engine.model_mut().synchronize_focus_from_tree();
        self.present_focus_backdrop();
    }

    fn activate_window(&self, window_id: WindowId) {
        if let Err(error) = self.writer.activate(window_id) {
            self.report_window_error("focus activation refused", window_id, error.to_string());
        }
    }

    fn raise_floating_windows(&self) {
        let order = self
            .engine
            .model()
            .floating_layer()
            .raise_sequence()
            .to_vec();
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
            self.backdrop.present(None);
            return;
        }
        let Some(display) = self.target_display() else {
            self.backdrop.present(None);
            return;
        };
        let owner = self.engine.model().focus_owner();
        let Some(placement) = FocusBackdropPlacement::for_tree(
            &self.engine.model().tree,
            owner,
            true,
            display.visible_frame,
        ) else {
            self.backdrop.present(None);
            return;
        };
        if let Some(node) = self.engine.model().tree.find_node(placement.node_id)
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
                self.backdrop.present(None);
                return;
            }
        }
        self.backdrop.present(Some(placement));
    }

    fn retain_current_standins(&mut self) {
        let keep = self
            .engine
            .model()
            .tree
            .all_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        self.standins.retain_presented(&keep);
    }

    fn report_observation_failure(&self, failure: &WindowObservationFailure) {
        let mut fields = BTreeMap::new();
        fields.insert("pid".into(), failure.pid.0.to_string());
        fields.insert("reason".into(), failure.reason.clone());
        self.diagnostics.report(DiagnosticEvent::new(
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
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    fn report_state_transition(&self, message: &str, key: &str, value: String) {
        let mut fields = BTreeMap::new();
        fields.insert(key.into(), value);
        self.diagnostics.report(DiagnosticEvent::new(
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

#[cfg(test)]
fn restore_settle_delay() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
fn restore_settle_delay() -> std::time::Duration {
    spool_domain::RESTORE_SETTLE
}

fn e2e_empty_desktop() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("SPOOL_E2E_EMPTY_DESKTOP").is_some_and(|value| value == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileDiagnostics {
    path: PathBuf,
}

impl FileDiagnostics {
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl DiagnosticsReporting for FileDiagnostics {
    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        let entry = json!({
            "ts": format!("{:.6}", unix_time()),
            "schema": SCHEMA,
            "stage": "diagnostic",
            "level": format!("{:?}", event.level).to_ascii_lowercase(),
            "message": event.message,
            "fields": event.fields,
            "privateFieldCount": event.private_fields.len(),
        });
        append_json_line(&self.path, &entry);
    }
}

fn append_json_line(path: &Path, value: &Value) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut line = serde_json::to_vec(value).unwrap_or_default();
        line.push(b'\n');
        let _ = file.write_all(&line);
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::{EngineHost, EngineUiPorts};
    use crate::standin_host::EngineStandIns;
    use spool_domain::{
        DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayId, DisplayInfo,
        EngineCommand, EngineCommandResult, FocusBackdropPlacement, FocusBackdropPresenting,
        FocusCommand, FocusDirection, FocusOwner, GeometryOutcome, InteractionPresenting,
        LayoutConfig, LiveWindow, ManualReconcileOutcome, Point, PointerCursor, PointerEvent,
        PointerOrigin, PointerReading, ProcessId, ReadError, ReconcileGate, Rect,
        Rect as DomainRect, RescueOutcome, SnapshotTarget, SpaceId, SplitOrientation, StandIn,
        StandInContent, StandInPresenter, Window, WindowFactChange, WindowFilterOptions, WindowId,
        WindowLayer, WindowLimits, WindowObservationFailure, WindowObserving, WindowReading,
        WindowWriteError, WindowWriting, frame_is_visible,
    };
    use spool_domain::{SystemEvent, SystemEventObserving};
    use std::cell::RefCell;
    use std::collections::{BTreeSet, HashMap};
    use std::rc::Rc;

    #[derive(Clone)]
    struct TestDesktop(Rc<RefCell<TestWorld>>);

    struct TestWorld {
        windows: Vec<LiveWindow>,
        limits: HashMap<WindowId, WindowLimits>,
        frames: HashMap<WindowId, Rect>,
        spaces: HashMap<WindowId, Vec<SpaceId>>,
        space: SpaceId,
        reads: usize,
        writes: usize,
        fail_spaces_for: Option<WindowId>,
        clamp_frames_to: Option<Rect>,
        reject_writes_for: Option<WindowId>,
        activated: Vec<WindowId>,
        raised: Vec<WindowId>,
        backdrop: Vec<Option<FocusBackdropPlacement>>,
        pointer: Point,
        layer_order: Vec<WindowId>,
        displays: Vec<DisplayInfo>,
    }

    impl WindowReading for TestDesktop {
        fn windows(
            &self,
            filter: WindowFilterOptions,
            display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            let mut world = self.0.borrow_mut();
            world.reads += 1;
            let current_space = world.space;
            Ok(world
                .windows
                .iter()
                .filter(|live| {
                    filter.allows_metadata(&live.window, ProcessId(999))
                        && (display.is_none()
                            || world
                                .spaces
                                .get(&live.id())
                                .is_some_and(|spaces| spaces.contains(&current_space)))
                })
                .map(|live| live.window.clone())
                .collect())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            let world = self.0.borrow();
            Ok(world
                .windows
                .iter()
                .find(|live| live.id() == window_id)
                .cloned()
                .map(|mut live| {
                    live.frame = world.frames.get(&window_id).copied();
                    live
                }))
        }

        fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(self
                .0
                .borrow()
                .limits
                .get(&window_id)
                .copied()
                .unwrap_or(WindowLimits::unconstrained()))
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(self.0.borrow().layer_order.clone())
        }
    }

    impl PointerReading for TestDesktop {
        fn pointer_location(&self) -> Result<Point, ReadError> {
            Ok(self.0.borrow().pointer)
        }
    }

    impl DisplayAndSpaceReading for TestDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            let world = self.0.borrow();
            if !world.displays.is_empty() {
                return Ok(world.displays.clone());
            }
            Ok(vec![DisplayInfo {
                id: DisplayId("test".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![world.space]),
                current_space: Some(world.space),
                name: "Test".into(),
                is_active: true,
            }])
        }

        fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![self.0.borrow().space]))
        }

        fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(self.0.borrow().space))
        }

        fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
            Ok(Some(25.0))
        }

        fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(self.0.borrow().space))
        }

        fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            let world = self.0.borrow();
            if world.fail_spaces_for == Some(window_id) {
                return Err(ReadError::Unavailable("synthetic Space read".into()));
            }
            Ok(world.spaces.get(&window_id).cloned())
        }
    }

    #[derive(Clone)]
    struct TestWriter(Rc<RefCell<TestWorld>>);

    impl WindowWriting for TestWriter {
        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let mut world = self.0.borrow_mut();
            world.writes += 1;
            if world.reject_writes_for == Some(window_id) {
                return Err(WindowWriteError::Platform("synthetic refusal".into()));
            }
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
            Ok(())
        }

        fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.0.borrow_mut().raised.push(window_id);
            Ok(())
        }

        fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.0.borrow_mut().activated.push(window_id);
            Ok(())
        }

        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
    }

    #[derive(Clone)]
    struct TestBackdrop(Rc<RefCell<TestWorld>>);

    impl FocusBackdropPresenting for TestBackdrop {
        fn present(&mut self, placement: Option<FocusBackdropPlacement>) {
            self.0.borrow_mut().backdrop.push(placement);
        }
    }

    #[derive(Default)]
    struct TestInteraction;

    impl InteractionPresenting for TestInteraction {
        fn present_drag_target(&mut self, _target: Option<Rect>) {}
        fn update_split_handles(&mut self, _placements: &[spool_domain::SplitHandlePlacement]) {}
        fn set_cursor(&mut self, _cursor: PointerCursor) {}
    }

    #[derive(Clone, Default)]
    struct TestObserver {
        calls: Rc<RefCell<Vec<Vec<ProcessId>>>>,
        starts: Rc<RefCell<usize>>,
        stops: Rc<RefCell<usize>>,
    }

    impl WindowObserving for TestObserver {
        fn set_on_change(&mut self, _on_change: Option<Box<dyn FnMut(WindowFactChange)>>) {}

        fn start(&mut self) -> Vec<WindowObservationFailure> {
            *self.starts.borrow_mut() += 1;
            Vec::new()
        }

        fn stop(&mut self) {
            *self.stops.borrow_mut() += 1;
        }

        fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
            self.calls.borrow_mut().push(pids.to_vec());
            Vec::new()
        }

        fn remove_application(&mut self, _pid: ProcessId) {}

        fn observed_application_count(&self) -> usize {
            0
        }
    }

    #[derive(Clone, Default)]
    struct TestEvents {
        starts: Rc<RefCell<usize>>,
        stops: Rc<RefCell<usize>>,
    }

    impl SystemEventObserving for TestEvents {
        fn set_on_event(&mut self, _on_event: Option<Box<dyn FnMut(SystemEvent)>>) {}

        fn start(&mut self) -> Result<(), String> {
            *self.starts.borrow_mut() += 1;
            Ok(())
        }

        fn stop(&mut self) {
            *self.stops.borrow_mut() += 1;
        }
    }

    #[derive(Clone, Default)]
    struct TestDiagnostics(Rc<RefCell<Vec<DiagnosticEvent>>>);

    impl DiagnosticsReporting for TestDiagnostics {
        fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
            level != spool_domain::DiagnosticLevel::Debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.0.borrow_mut().push(event);
        }
    }

    #[derive(Default)]
    struct TestStandIns {
        stand_in: Option<(WindowId, Rect)>,
    }

    impl StandInPresenter for TestStandIns {
        fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}
        fn dismiss(&mut self, _stand_in: StandIn) {}
        fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
        fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    }

    impl EngineStandIns for TestStandIns {
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn drain_events(&mut self) {}
        fn dismiss_all(&mut self) {}
        fn retain_presented(&mut self, _keep: &BTreeSet<WindowId>) {}
        fn stand_in_at(&self, point: Point) -> Option<WindowId> {
            self.stand_in
                .filter(|(_, rect)| rect.contains(point))
                .map(|(window_id, _)| window_id)
        }
    }

    #[derive(Clone, Default)]
    struct RecordingEngineStandIns {
        events: Rc<RefCell<Vec<String>>>,
        presented: BTreeSet<WindowId>,
    }

    impl StandInPresenter for RecordingEngineStandIns {
        fn present(&mut self, stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {
            self.presented.insert(stand_in);
            self.events
                .borrow_mut()
                .push(format!("present:{}", stand_in.0));
        }

        fn dismiss(&mut self, stand_in: StandIn) {
            if self.presented.remove(&stand_in) {
                self.events
                    .borrow_mut()
                    .push(format!("dismiss:{}", stand_in.0));
            }
        }
    }

    impl EngineStandIns for RecordingEngineStandIns {
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn drain_events(&mut self) {}
        fn dismiss_all(&mut self) {
            let ids = self.presented.iter().copied().collect::<Vec<_>>();
            for window_id in ids {
                self.dismiss(window_id);
            }
        }
        fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
            let remove = self.presented.difference(keep).copied().collect::<Vec<_>>();
            for window_id in remove {
                self.dismiss(window_id);
            }
        }
    }

    fn live_window(id: WindowId) -> LiveWindow {
        LiveWindow {
            window: Window {
                id,
                pid: ProcessId(9),
                app_name: Some("Synthetic".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            },
            frame: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            title: Some("Synthetic".into()),
            subrole: Some(["AX", "StandardWindow"].concat()),
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn host_with_state() -> (
        EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
        Rc<RefCell<TestWorld>>,
        TestDiagnostics,
    ) {
        host_with_state_and_stand_ins(Box::new(TestStandIns::default()))
    }

    fn host_with_state_and_stand_ins(
        stand_ins: Box<dyn EngineStandIns>,
    ) -> (
        EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
        Rc<RefCell<TestWorld>>,
        TestDiagnostics,
    ) {
        let world = TestWorld {
            windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
            limits: HashMap::from([
                (WindowId(1), WindowLimits::unconstrained()),
                (WindowId(2), WindowLimits::unconstrained()),
            ]),
            frames: HashMap::new(),
            spaces: HashMap::from([
                (WindowId(1), vec![SpaceId(7)]),
                (WindowId(2), vec![SpaceId(7)]),
            ]),
            space: SpaceId(7),
            reads: 0,
            writes: 0,
            fail_spaces_for: None,
            clamp_frames_to: None,
            reject_writes_for: None,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            layer_order: Vec::new(),
            displays: Vec::new(),
        };
        let state = Rc::new(RefCell::new(world));
        let diagnostics = TestDiagnostics::default();
        let host = EngineHost::new(
            LayoutConfig {
                padding: spool_domain::LayoutPadding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                    right: 0.0,
                },
                gap: 0.0,
                ..LayoutConfig::default()
            },
            TestDesktop(state.clone()),
            TestWriter(state.clone()),
            diagnostics.clone(),
            Box::new(TestObserver::default()),
            Box::new(TestEvents::default()),
            EngineUiPorts::new(
                stand_ins,
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
        );
        (host, state, diagnostics)
    }

    fn host() -> EngineHost<TestDesktop, TestWriter, TestDiagnostics> {
        host_with_state().0
    }

    #[test]
    fn startup_builds_the_current_space_tree_in_active_order() {
        let mut host = host();
        host.start();
        assert_eq!(host.tiled_window_count(), 2);
        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(1), WindowId(2)]
        );
        assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    }

    #[test]
    fn toggle_and_layout_share_the_engine_command_entry() {
        let mut host = host();
        host.start();

        assert_eq!(
            host.execute(EngineCommand::Layout(SplitOrientation::Vertical)),
            EngineCommandResult::Layout {
                status: spool_domain::LayoutCommandStatus::Changed,
                orientation: SplitOrientation::Vertical,
            }
        );
        assert_eq!(
            host.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        );
        assert!(!host.is_enabled());
        assert_eq!(
            host.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: true
            }
        );
        assert!(host.is_enabled());
    }

    #[test]
    fn manual_reconcile_corrects_geometry_before_returning_ran() {
        let (mut host, world, _) = host_with_state();
        host.start();
        let leaf_id = host.engine.model().tree.find_leaf(WindowId(1)).unwrap().0;
        let expected = host
            .engine
            .model()
            .tree
            .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
        let displaced = Rect::new(
            expected.origin.x + 120.0,
            expected.origin.y,
            expected.size.width,
            expected.size.height,
        );
        world.borrow_mut().frames.insert(WindowId(1), displaced);

        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    }

    #[test]
    fn manual_reconcile_queues_behind_a_gate_and_disabled_does_no_work() {
        let (mut host, world, _) = host_with_state();
        host.start();
        host.set_gate(ReconcileGate::Dragging, false);
        let reads = world.borrow().reads;
        let writes = world.borrow().writes;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
        assert_eq!(world.borrow().reads, reads);
        assert_eq!(world.borrow().writes, writes);

        host.set_gate(ReconcileGate::Dragging, true);
        assert_eq!(
            host.execute(EngineCommand::Toggle),
            EngineCommandResult::Toggled {
                tiling_enabled: false
            }
        );
        let reads = world.borrow().reads;
        let writes = world.borrow().writes;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Disabled);
        assert_eq!(world.borrow().reads, reads);
        assert_eq!(world.borrow().writes, writes);
    }

    #[test]
    fn window_facts_only_mark_dirty_until_the_next_tick() {
        let (mut host, world, _) = host_with_state();
        host.start();
        let reads = world.borrow().reads;
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        assert_eq!(
            world.borrow().reads,
            reads,
            "the event itself must not reconcile"
        );
        host.on_tick();
        assert!(
            world.borrow().reads > reads,
            "the next tick runs the sync pass"
        );
    }

    #[test]
    fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
        let (mut host, world, _) = host_with_state();
        host.start();
        assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
        let space_one_tree = host.engine.model().tree.clone();

        for window_id in [WindowId(3), WindowId(4)] {
            world.borrow_mut().windows.push(live_window(window_id));
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(8)]);
        }
        world.borrow_mut().space = SpaceId(8);
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(3), WindowId(4)]
        );

        let root = host.engine.model().tree.root().unwrap().clone();
        world.borrow_mut().windows.push(live_window(WindowId(5)));
        world
            .borrow_mut()
            .spaces
            .insert(WindowId(5), vec![SpaceId(8)]);
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert_eq!(host.engine.model().tree.root().unwrap().id(), root.id());
        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(3), WindowId(5), WindowId(4)]
        );

        world.borrow_mut().space = SpaceId(7);
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert_eq!(host.engine.model().tree, space_one_tree);
    }

    #[test]
    fn hidden_and_minimized_windows_release_their_slot_and_rejoin() {
        let (mut host, world, _) = host_with_state();
        host.start();
        world.borrow_mut().windows[0].is_hidden = true;
        world.borrow_mut().windows[0].window.is_on_screen = false;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert!(
            !host
                .engine
                .model()
                .tree
                .all_window_ids()
                .contains(&WindowId(1))
        );

        world.borrow_mut().windows[0].is_hidden = false;
        world.borrow_mut().windows[0].window.is_on_screen = true;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert!(
            host.engine
                .model()
                .tree
                .all_window_ids()
                .contains(&WindowId(1))
        );

        world.borrow_mut().windows[0].is_minimized = true;
        world.borrow_mut().windows[0].window.is_on_screen = false;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert!(
            !host
                .engine
                .model()
                .tree
                .all_window_ids()
                .contains(&WindowId(1))
        );
    }

    #[test]
    fn unreadable_space_membership_is_diagnosed_not_treated_as_empty() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        world.borrow_mut().fail_spaces_for = Some(WindowId(1));
        world.borrow_mut().windows[0].window.is_on_screen = false;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert!(
            host.engine
                .model()
                .tree
                .all_window_ids()
                .contains(&WindowId(1)),
            "a read failure is not evidence that the window left"
        );
        assert!(diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.fields.get("window") == Some(&"1".into())
        }));
    }

    #[test]
    fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
        let (mut host, world, _) = host_with_state();
        host.start();
        let leaf_a = spool_domain::ContainerNode::leaf(spool_domain::NodeId(101), WindowId(1));
        let leaf_b = spool_domain::ContainerNode::leaf(spool_domain::NodeId(102), WindowId(2));
        let root = spool_domain::ContainerNode::Split {
            id: spool_domain::NodeId(103),
            orientation: SplitOrientation::Horizontal,
            children: vec![leaf_a.clone(), leaf_b],
            ratios: vec![0.35, 0.65],
        };
        host.engine.model_mut().tree.set_root(Some(root.clone()));
        let initial_expected = host
            .engine
            .model()
            .tree
            .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_a.id()];
        world.borrow_mut().frames.insert(
            WindowId(1),
            Rect::new(
                initial_expected.origin.x + 80.0,
                initial_expected.origin.y,
                initial_expected.size.width,
                initial_expected.size.height,
            ),
        );
        world.borrow_mut().windows.push(live_window(WindowId(3)));
        world
            .borrow_mut()
            .spaces
            .insert(WindowId(3), vec![SpaceId(7)]);

        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        let current_root = host.engine.model().tree.root().unwrap();
        assert_eq!(current_root.id(), root.id());
        assert_eq!(current_root.ratios(), &[0.35, 0.65]);
        assert!(host.engine.model().tree.find_leaf(WindowId(3)).is_some());
        let corrected_leaf = host.engine.model().tree.find_leaf(WindowId(1)).unwrap().0;
        let corrected = host
            .engine
            .model()
            .tree
            .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
        assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
    }

    #[test]
    fn manual_reconcile_retries_an_effect_after_timed_unconfirmed_give_up() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        let expected = world.borrow().frames[&WindowId(1)];
        let clamped = Rect::new(
            expected.origin.x + 100.0,
            expected.origin.y,
            expected.size.width,
            expected.size.height,
        );
        world.borrow_mut().frames.insert(WindowId(1), clamped);
        world.borrow_mut().clamp_frames_to = Some(clamped);

        for _ in 0..2 {
            host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
            host.on_tick();
        }
        assert!(diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window frame not as requested on consecutive passes"
        }));
        world.borrow_mut().clamp_frames_to = None;
        let writes = world.borrow().writes;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
        assert!(world.borrow().writes > writes);
        assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    }

    #[test]
    fn a_space_switch_dismisses_old_stand_ins_before_presenting_the_new_space() {
        let window_id = WindowId(1);
        let world = TestWorld {
            windows: vec![live_window(window_id)],
            limits: HashMap::from([(
                window_id,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::new(),
            spaces: HashMap::from([(window_id, vec![SpaceId(7)])]),
            space: SpaceId(7),
            reads: 0,
            writes: 0,
            fail_spaces_for: None,
            clamp_frames_to: None,
            reject_writes_for: None,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            layer_order: Vec::new(),
            displays: Vec::new(),
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let events = standins.events.clone();
        let mut host = EngineHost::new(
            LayoutConfig {
                padding: spool_domain::LayoutPadding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                    right: 0.0,
                },
                gap: 0.0,
                ..LayoutConfig::default()
            },
            TestDesktop(state.clone()),
            TestWriter(state.clone()),
            TestDiagnostics::default(),
            Box::new(TestObserver::default()),
            Box::new(TestEvents::default()),
            EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
        );

        host.start();
        assert_eq!(events.borrow().as_slice(), &["present:1"]);

        state.borrow_mut().space = SpaceId(8);
        state
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();

        let kinds = events
            .borrow()
            .iter()
            .map(|event| event.split(':').next().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            vec!["present", "dismiss", "present"],
            "old Space stand-in must be destroyed before the new layout presents: {:?}",
            events.borrow()
        );
    }

    #[test]
    fn rescue_skips_the_engines_own_parked_window_and_moves_a_genuine_orphan() {
        let (mut host, world, diagnostics) = host_with_state();
        world.borrow_mut().windows.truncate(1);
        world.borrow_mut().limits.insert(
            WindowId(1),
            WindowLimits {
                min_width: Some(2_000.0),
                min_height: Some(1_200.0),
                ..WindowLimits::unconstrained()
            },
        );
        host.start();
        assert!(
            host.engine
                .model()
                .layout_memory
                .parks_real_window(WindowId(1))
        );

        let orphan = live_window(WindowId(9));
        world.borrow_mut().windows.push(orphan);
        world
            .borrow_mut()
            .frames
            .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));

        let outcome = host.rescue();
        assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
        assert_eq!(
            world.borrow().frames[&WindowId(1)],
            Rect::new(999.0, 774.0, 2000.0, 1500.0)
        );
        assert!(world.borrow().frames[&WindowId(9)].origin.x < 1000.0);
        assert!(!diagnostics.0.borrow().iter().any(|event| {
            event.message == "window rescued from offscreen"
                && event.fields.get("window") == Some(&"1".to_string())
        }));
    }

    #[test]
    fn startup_runs_orphan_rescue_before_the_initial_layout() {
        let (mut host, world, diagnostics) = host_with_state();
        world.borrow_mut().windows.truncate(1);
        let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
        {
            let mut world = world.borrow_mut();
            world.frames.insert(WindowId(1), offscreen);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == WindowId(1))
                .unwrap()
                .window
                .cg_bounds = Some(offscreen);
        }
        host.start();
        assert!(diagnostics.0.borrow().iter().any(|event| {
            event.message == "window rescued from offscreen"
                && event.fields.get("window") == Some(&"1".to_string())
        }));
    }

    #[test]
    fn rescue_reports_an_unreadable_frame_instead_of_claiming_nothing_to_do() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        world.borrow_mut().windows.push(live_window(WindowId(9)));
        let outcome = host.rescue();
        assert_eq!(outcome.scanned, 3);
        assert_eq!(outcome.unreadable(), 1);
        assert!(diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window frame unreadable during rescue"
                && event.fields.get("window") == Some(&"9".to_string())
        }));
    }

    #[test]
    fn graceful_restore_counts_each_refused_window_exactly_once() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        {
            let mut world = world.borrow_mut();
            for (window_id, frame) in [
                (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
                (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
            ] {
                world.frames.insert(window_id, frame);
                world
                    .windows
                    .iter_mut()
                    .find(|window| window.id() == window_id)
                    .unwrap()
                    .window
                    .cg_bounds = Some(frame);
            }
            world.reject_writes_for = Some(WindowId(2));
        }
        let before = diagnostics.0.borrow().len();
        assert_eq!(host.graceful_restore(), 1);
        assert_eq!(
            diagnostics
                .0
                .borrow()
                .iter()
                .skip(before)
                .filter(|event| {
                    event.level == spool_domain::DiagnosticLevel::Error
                        && event.fields.get("window") == Some(&"2".to_string())
                })
                .count(),
            1
        );
        assert!(frame_is_visible(
            world.borrow().frames[&WindowId(1)],
            &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
        ));
    }

    #[test]
    fn a_managed_window_visible_on_a_secondary_display_is_left_alone() {
        let (mut host, world, diagnostics) = host_with_state();
        world.borrow_mut().displays = vec![
            DisplayInfo {
                id: DisplayId("main".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceId(7)]),
                current_space: Some(SpaceId(7)),
                name: "Main".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("second".into()),
                frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
                menu_bar_height: 0.0,
                spaces: Some(vec![SpaceId(7)]),
                current_space: Some(SpaceId(7)),
                name: "Second".into(),
                is_active: false,
            },
        ];
        host.start();
        let secondary = Rect::new(1200.0, 100.0, 500.0, 400.0);
        {
            let mut world = world.borrow_mut();
            world.frames.insert(WindowId(2), secondary);
            let window = world
                .windows
                .iter_mut()
                .find(|window| window.id() == WindowId(2))
                .unwrap();
            window.frame = Some(secondary);
            window.window.cg_bounds = Some(secondary);
        }
        let writes = world.borrow().writes;
        let errors = diagnostics.0.borrow().len();
        assert_eq!(host.graceful_restore(), 0);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().frames[&WindowId(2)], secondary);
        assert_eq!(diagnostics.0.borrow().len(), errors);
    }

    #[test]
    fn graceful_restore_includes_managed_floating_windows() {
        let (mut host, world, _) = host_with_state();
        host.start();
        host.engine.add_floating_window(WindowId(2));
        let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
        {
            let mut world = world.borrow_mut();
            world.frames.insert(WindowId(2), offscreen);
            let window = world
                .windows
                .iter_mut()
                .find(|window| window.id() == WindowId(2))
                .unwrap();
            window.frame = Some(offscreen);
            window.window.cg_bounds = Some(offscreen);
        }
        assert_eq!(host.graceful_restore(), 0);
        assert!(frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
        ));
    }

    #[test]
    fn hidden_and_minimized_managed_windows_are_not_restored() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        {
            let mut world = world.borrow_mut();
            let hidden = world
                .windows
                .iter_mut()
                .find(|window| window.id() == WindowId(1))
                .unwrap();
            hidden.is_hidden = true;
            hidden.frame = Some(Rect::new(2_000.0, 100.0, 500.0, 400.0));
            hidden.window.cg_bounds = hidden.frame;
            let minimized = world
                .windows
                .iter_mut()
                .find(|window| window.id() == WindowId(2))
                .unwrap();
            minimized.is_minimized = true;
            minimized.frame = Some(Rect::new(2_100.0, 100.0, 500.0, 400.0));
            minimized.window.cg_bounds = minimized.frame;
            world
                .frames
                .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
            world
                .frames
                .insert(WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0));
        }
        let before = diagnostics.0.borrow().len();
        assert_eq!(host.graceful_restore(), 0);
        assert_eq!(diagnostics.0.borrow().len(), before);
    }

    #[test]
    fn shutdown_restores_once_and_reuses_the_same_result() {
        let (mut host, world, diagnostics) = host_with_state();
        host.start();
        world
            .borrow_mut()
            .frames
            .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
        let first = host.shutdown();
        assert!(first.restore_executed);
        assert_eq!(first.unrestored, 0);
        let writes = world.borrow().writes;
        let diagnostics_after_first = diagnostics.0.borrow().len();
        let second = host.shutdown();
        assert!(!second.restore_executed);
        assert_eq!(second.unrestored, first.unrestored);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
    }

    #[test]
    fn focus_command_activates_the_winner_and_presents_the_same_owner() {
        let (mut host, world, _) = host_with_state();
        host.start();

        let result = host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        });
        assert!(matches!(
            result,
            EngineCommandResult::Focused {
                owner: FocusOwner::Tiling(_),
                focused_window: Some(WindowId(2)),
                ..
            }
        ));
        assert_eq!(world.borrow().activated, vec![WindowId(2)]);
        let last = world.borrow().backdrop.last().cloned().flatten();
        assert_eq!(
            last.as_ref().map(|placement| placement.node_id),
            Some(host.engine.model().tree.find_leaf(WindowId(2)).unwrap().0)
        );

        host.execute(EngineCommand::Toggle);
        assert_eq!(world.borrow().backdrop.last(), Some(&None));
    }

    fn dialog_window(id: WindowId) -> LiveWindow {
        let mut window = live_window(id);
        window.subrole = Some(["AX", "Dialog"].concat());
        window
    }

    fn host_with_dialog() -> (
        EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
        Rc<RefCell<TestWorld>>,
        TestDiagnostics,
        WindowId,
    ) {
        let (mut host, world, diagnostics) = host_with_state();
        let id = WindowId(3);
        world.borrow_mut().windows.push(dialog_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
        world
            .borrow_mut()
            .frames
            .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
        host.start();
        let _ = host.execute(EngineCommand::Focus {
            command: FocusCommand::Floating,
            floating_entry: None,
        });
        assert_eq!(host.focused_window_id(), Some(id));
        (host, world, diagnostics, id)
    }

    #[test]
    fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
        let (mut host, world, _, id) = host_with_dialog();
        let before = world.borrow().frames[&id];
        let moved = host
            .move_floating(FocusDirection::Right)
            .expect("a focused float accepts a move");
        assert_eq!(moved, GeometryOutcome::Applied);
        let after_move = world.borrow().frames[&id];
        assert_eq!(
            after_move.origin.x,
            before.origin.x + spool_domain::MOVE_STEP
        );
        assert_eq!(after_move.origin.y, before.origin.y);

        let resized = host
            .resize_floating(FocusDirection::Down)
            .expect("a focused float accepts a resize");
        assert_eq!(resized, GeometryOutcome::Applied);
        let after_resize = world.borrow().frames[&id];
        assert_eq!(
            after_resize.size.height,
            after_move.size.height + spool_domain::RESIZE_STEP
        );
    }

    #[test]
    fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
        let (mut host, world, diagnostics, id) = host_with_dialog();
        world.borrow_mut().reject_writes_for = Some(id);
        assert_eq!(
            host.move_floating(FocusDirection::Left),
            Some(GeometryOutcome::Refused)
        );
        assert!(diagnostics.0.borrow().iter().any(|event| {
            event.message == "floating geometry write refused"
                && event.fields.get("window") == Some(&id.0.to_string())
        }));
    }

    #[test]
    fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
        let (mut host, world, _, id) = host_with_dialog();
        let before = world.borrow().frames[&id];
        let clamped = Rect::new(
            before.origin.x + 10.0,
            before.origin.y,
            before.size.width,
            before.size.height,
        );
        world.borrow_mut().clamp_frames_to = Some(clamped);
        assert_eq!(
            host.move_floating(FocusDirection::Right),
            Some(GeometryOutcome::Clamped(clamped))
        );
    }

    #[test]
    fn floating_raise_is_bottom_to_top_and_active_float_is_activated() {
        let (mut host, world, _, id) = host_with_dialog();
        world.borrow_mut().raised.clear();
        world.borrow_mut().activated.clear();
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Floating,
            floating_entry: None,
        });
        assert_eq!(world.borrow().activated, vec![id]);
        assert_eq!(host.floating_order(), vec![id]);
        assert!(world.borrow().raised.contains(&id));
    }

    #[test]
    fn active_floating_settle_rejects_reentrant_focus_toggle_and_geometry() {
        let (mut host, _, _, id) = host_with_dialog();
        host.set_floating_geometry_settling_for_test(true);
        let focused_before = host.focused_window_id();
        let _ = host.execute(EngineCommand::Focus {
            command: FocusCommand::Tiling,
            floating_entry: None,
        });
        assert_eq!(host.focused_window_id(), focused_before);
        assert_eq!(
            host.execute(EngineCommand::ToggleFloating),
            EngineCommandResult::ToggledFloating { layer: None }
        );
        assert_eq!(host.move_floating(FocusDirection::Right), None);
        assert_eq!(host.focused_window_id(), Some(id));
        assert!(host.floating_order().contains(&id));
    }

    fn install_drag_tree(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
        let first = spool_domain::ContainerNode::leaf(spool_domain::NodeId(1), WindowId(1));
        let second = spool_domain::ContainerNode::leaf(spool_domain::NodeId(2), WindowId(2));
        let root = spool_domain::ContainerNode::split(
            spool_domain::NodeId(3),
            SplitOrientation::Horizontal,
            vec![first.clone(), second],
            Some(vec![0.5, 0.5]),
        );
        host.engine.model_mut().tree.set_root(Some(root));
        host.engine
            .model_mut()
            .tree
            .set_focused_node(Some(first.id()));
    }

    #[test]
    fn layer_order_drives_real_drag_source_and_success_swaps_once() {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();

        world.borrow_mut().pointer = Point::new(250.0, 400.0);
        world.borrow_mut().layer_order = vec![WindowId(9001), WindowId(202), WindowId(1)];
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::COMMAND | spool_domain::KeyModifiers::OPTION,
            origin: PointerOrigin::Global,
        });
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);

        world.borrow_mut().pointer = Point::new(750.0, 400.0);
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Global,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Global,
        });

        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(2), WindowId(1)]
        );
        let mark = host
            .scheduler
            .take_for_tick()
            .expect("the successful drop requests one reconcile");
        assert!(
            mark.contains(spool_domain::DirtyReason::ManualReconcile),
            "the tree change must request reconcile exactly through the drag path"
        );
    }

    #[test]
    fn armed_miss_and_unarmed_drag_leave_no_drag_dirty_mark() {
        for modifiers in [
            spool_domain::KeyModifiers::COMMAND | spool_domain::KeyModifiers::OPTION,
            spool_domain::KeyModifiers::empty(),
        ] {
            let (mut host, world, _) = host_with_state();
            host.start();
            install_drag_tree(&mut host);
            let _ = host.scheduler.take_for_tick();

            world.borrow_mut().pointer = Point::new(250.0, 400.0);
            world.borrow_mut().layer_order = vec![WindowId(1)];
            host.on_pointer_event(PointerEvent::MouseDown {
                modifiers,
                origin: PointerOrigin::Local,
            });
            world.borrow_mut().pointer = Point::new(1100.0, 400.0);
            host.on_pointer_event(PointerEvent::MouseUp {
                origin: PointerOrigin::Local,
            });

            assert_eq!(
                host.engine.model().tree.all_window_ids(),
                vec![WindowId(1), WindowId(2)]
            );
            assert!(
                host.scheduler.take_for_tick().is_none(),
                "an unarmed or missed drop has no tree change to reconcile"
            );
        }
    }

    #[test]
    fn modifiers_are_latched_at_mouse_down_not_read_at_mouse_up() {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();

        world.borrow_mut().pointer = Point::new(250.0, 400.0);
        world.borrow_mut().layer_order = vec![WindowId(1)];
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Global,
        });
        world.borrow_mut().pointer = Point::new(750.0, 400.0);
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Global,
        });

        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(1), WindowId(2)]
        );
    }

    #[test]
    fn split_handle_drag_changes_only_the_adjacent_ratio_and_keeps_the_gate_until_mouse_up() {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        host.engine.model_mut().tree.config.gap = 10.0;
        let _ = host.scheduler.take_for_tick();

        world.borrow_mut().pointer = Point::new(500.0, 400.0);
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
        });
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);

        world.borrow_mut().pointer = Point::new(600.0, 400.0);
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
        });
        let ratios = host.engine.model().tree.root().unwrap().ratios().to_vec();
        assert!(
            ratios[0] > 0.5 && ratios[1] < 0.5,
            "ratios must follow the drag: {ratios:?}"
        );
        assert_eq!(ratios[0] + ratios[1], 1.0);

        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
        });
        assert!(
            host.scheduler
                .take_for_tick()
                .expect("the explicit queued manual reconcile survives the gate")
                .contains(spool_domain::DirtyReason::ManualReconcile)
        );
    }

    #[test]
    fn a_vanished_drag_source_releases_the_gate_without_opening_early_for_another_drag() {
        let (mut host, world, _) = host_with_state();
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();

        world.borrow_mut().pointer = Point::new(250.0, 400.0);
        world.borrow_mut().layer_order = vec![WindowId(1)];
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Global,
        });
        host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    }

    #[test]
    fn a_stand_in_drag_uses_the_same_tree_swap_and_reconcile_request() {
        let standins = TestStandIns {
            stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
        };
        let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
        host.start();
        install_drag_tree(&mut host);
        let _ = host.scheduler.take_for_tick();

        world.borrow_mut().pointer = Point::new(250.0, 400.0);
        world.borrow_mut().layer_order.clear();
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::COMMAND | spool_domain::KeyModifiers::OPTION,
            origin: PointerOrigin::Local,
        });
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
        world.borrow_mut().pointer = Point::new(750.0, 400.0);
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
        });

        assert_eq!(
            host.engine.model().tree.all_window_ids(),
            vec![WindowId(2), WindowId(1)]
        );
        assert!(
            host.scheduler
                .take_for_tick()
                .expect("a stand-in swap requests reconcile")
                .contains(spool_domain::DirtyReason::ManualReconcile)
        );
    }
}
