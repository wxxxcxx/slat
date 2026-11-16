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
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayInfo, DragGesture,
    EngineCommand, EngineCommandResult, EngineState, FloatingGeometry, FocusBackdropPlacement,
    FocusBackdropPresenting, FocusDirection, FocusOwner, GeometryOutcome, InteractionPresenting,
    LayoutConfig, PointerEventObserving, PointerReading, ProcessId, ReconcileGate,
    ReconcileScheduler, Rect, SharedDragGate, SplitHandleDrag, SyncStep, SystemEventObserving,
    WindowFilterOptions, WindowId, WindowObservationFailure, WindowObserving, WindowReading,
    WindowWriting, apply_layout, split_handle_placements,
};
#[cfg(debug_assertions)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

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
    D: WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    engine: EngineState,
    desktop: D,
    writer: W,
    diagnostics: G,
    desktop_diagnostics: G,
    observer: Box<dyn WindowObserving>,
    events: Box<dyn SystemEventObserving>,
    pointer: Box<dyn PointerEventObserving>,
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
    session_window_set: Option<BTreeSet<(WindowId, bool)>>,
    last_session_poll: Option<Instant>,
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
            desktop,
            writer,
            diagnostics,
            desktop_diagnostics,
            observer,
            events,
            pointer,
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
            session_window_set: None,
            last_session_poll: None,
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
                self.backdrop.present(None, None);
                self.cancel_all_pointer_interactions();
            }
            EngineCommandResult::ToggledFloating { layer: Some(_) } => {
                self.apply_current_layout();
                self.retain_managed_standins();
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
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop() {
            return;
        }
        self.sync_visible_spaces();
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

    pub(super) fn sync_windows(&mut self) {
        if !self.engine.tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop() {
            return;
        }
        self.sync_visible_spaces();
    }

    fn sync_visible_spaces(&mut self) {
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
            self.apply_layout_for(&display);
        }
        self.retain_managed_standins();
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
            self.engine.switch_space(space);
        }
        for step in SyncStep::steps(membership_changed) {
            if step == SyncStep::FocusCheck {
                self.check_and_update_focus();
            }
        }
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
        if self.engine.current_space() == Some(active_space) {
            return;
        }
        // Stand-ins are transient windows tied to their own Space. Keep them
        // alive while switching so returning to a Space can reuse them; only
        // actual removal from the managed roster dismisses a stand-in.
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

        // Global membership reconcile also catches windows that appeared or
        // moved into an already-initialized but currently invisible Space.
        // It only mutates the retained tree; layouts for invisible Spaces are
        // intentionally deferred until that Space becomes visible.
        let initialized = self.engine.initialized_spaces();
        if !initialized.is_empty() {
            let displays = self.desktop.displays().unwrap_or_default();
            for window in &all_open {
                let Ok(Some(live)) = self.desktop.live_window(window.id) else {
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
                        .tree_for_space(target_space)
                        .is_some_and(|tree| tree.find_leaf(window.id).is_some())
                        || self.engine.model().floating_layer().contains(window.id)
                    {
                        continue;
                    }
                    let bounds = displays
                        .iter()
                        .find(|candidate| {
                            candidate
                                .spaces
                                .as_ref()
                                .is_some_and(|spaces| spaces.contains(&target_space))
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
                &self.desktop_diagnostics,
                self.standins.as_mut(),
                &mut model.layout_memory,
            );
        }
        if let Some(space) = self.engine.current_space() {
            let placements =
                split_handle_placements(&self.engine.model().tree, display.visible_frame);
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
        let focused_space = self.engine.initialized_spaces().into_iter().find(|space| {
            self.engine
                .tree_for_space(*space)
                .is_some_and(|tree| tree.find_leaf(focused.id()).is_some())
        });
        let Some(space) = focused_space else {
            self.present_focus_backdrop();
            return;
        };
        if self.engine.current_space() != Some(space) {
            self.engine.switch_space(space);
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
            self.backdrop.present(None, None);
            return;
        }
        let Some(display) = self.target_display() else {
            self.backdrop.present(None, None);
            return;
        };
        let owner = self.engine.model().focus_owner();
        let Some(placement) = FocusBackdropPlacement::for_tree(
            &self.engine.model().tree,
            owner,
            true,
            display.visible_frame,
        ) else {
            self.backdrop.present(None, None);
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
        let Ok(windows) = self.desktop.windows(WindowFilterOptions::all(), None) else {
            return;
        };
        let snapshot = windows
            .into_iter()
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
            .model()
            .all_managed_window_ids()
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

#[cfg(test)]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    std::time::Duration::ZERO
}

#[cfg(not(test))]
pub(super) fn restore_settle_delay() -> std::time::Duration {
    spool_domain::RESTORE_SETTLE
}
