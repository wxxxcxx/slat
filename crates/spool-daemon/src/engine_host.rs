use crate::standin_host::EngineStandIns;
use serde_json::{Value, json};
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayInfo, EngineCommand,
    EngineCommandResult, EngineState, FocusBackdropPlacement, FocusBackdropPresenting, FocusOwner,
    LayoutConfig, ManualReconcileOutcome, ProcessId, ReconcileGate, ReconcileScheduler, SyncStep,
    SystemEvent, SystemEventObserving, WindowFactChange, WindowFilterOptions, WindowId,
    WindowObservationFailure, WindowObserving, WindowReading, WindowWriting, apply_layout,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "engine-v1";

pub(crate) struct EngineUiPorts {
    standins: Box<dyn EngineStandIns>,
    backdrop: Box<dyn FocusBackdropPresenting>,
}

impl EngineUiPorts {
    pub(crate) fn new(
        standins: Box<dyn EngineStandIns>,
        backdrop: Box<dyn FocusBackdropPresenting>,
    ) -> Self {
        Self { standins, backdrop }
    }
}

pub(crate) struct EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading,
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
    desktop_io_enabled: bool,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading,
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
            desktop_io_enabled: true,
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
        self.retile_and_apply();
    }

    pub(crate) fn stop(&mut self) {
        self.observer.stop();
        self.events.stop();
        self.standins.stop();
        self.standins.dismiss_all();
    }

    pub(crate) fn execute(&mut self, command: EngineCommand) -> EngineCommandResult {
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
            }
            EngineCommandResult::Layout {
                status: spool_domain::LayoutCommandStatus::Changed,
                ..
            } => self.apply_current_layout(),
            EngineCommandResult::Layout { .. } => {}
            EngineCommandResult::Focused { focused_window, .. } => {
                if let Some(window_id) = focused_window {
                    self.activate_window(window_id);
                }
                self.present_focus_backdrop();
            }
        }
        result
    }

    pub(crate) fn on_window_fact(&mut self, change: WindowFactChange) {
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

    pub(crate) fn is_enabled(&self) -> bool {
        self.engine.tiling_enabled()
    }

    pub(crate) fn tiled_window_count(&self) -> usize {
        self.engine.model().tree.all_window_ids().len()
    }

    pub(crate) fn floating_window_count(&self) -> usize {
        0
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
    }

    #[cfg(debug_assertions)]
    pub(crate) fn disable_desktop_io_for_e2e(&mut self) {
        self.desktop_io_enabled = false;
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
        let window_ids = match self
            .desktop
            .windows(WindowFilterOptions::standard_visible(), Some(&display.id))
        {
            Ok(windows) => windows
                .into_iter()
                .map(|window| window.id)
                .collect::<Vec<_>>(),
            Err(error) => {
                self.report_error("current Space windows unreadable", error.to_string());
                return;
            }
        };
        for window_id in &window_ids {
            self.engine
                .forget_from_other_spaces(*window_id, active_space);
        }
        self.engine.retile(&window_ids, display.visible_frame);
        self.observe_managed_applications(&window_ids);
        self.retain_current_standins();
        self.apply_layout_for(&display);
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

        let tree_is_empty = self.engine.model().tree.all_window_ids().is_empty();
        if !tree_is_empty {
            return;
        }
        let windows = match self
            .desktop
            .windows(WindowFilterOptions::standard_visible(), Some(&display.id))
        {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("first visit to Space unreadable", error.to_string());
                return;
            }
        };
        let mut seen = BTreeSet::new();
        let window_ids = windows
            .into_iter()
            .filter_map(|window| seen.insert(window.id).then_some(window.id))
            .collect::<Vec<_>>();
        for window_id in &window_ids {
            self.engine
                .forget_from_other_spaces(*window_id, active_space);
        }
        self.engine
            .model_mut()
            .tree
            .insert_dwindle(&window_ids, display.visible_frame);
        self.engine.model_mut().synchronize_focus_from_tree();
    }

    fn reconcile_membership(
        &mut self,
        current_space: spool_domain::SpaceId,
        display: &DisplayInfo,
    ) -> Result<bool, String> {
        let current_windows = self
            .desktop
            .windows(WindowFilterOptions::standard_visible(), Some(&display.id))
            .map_err(|error| error.to_string())?;
        let all_open = self
            .desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| error.to_string())?;
        let current_ids = current_windows
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<_>>();
        let all_open_ids = all_open
            .iter()
            .map(|window| window.id)
            .collect::<BTreeSet<_>>();

        let mut changed = false;

        // A window moving between Spaces must leave any already initialized
        // tree before joining the current one. This preserves both trees while
        // ensuring a window has exactly one tree owner.
        for window in &current_windows {
            for space in self.engine.initialized_spaces() {
                if space != current_space
                    && self
                        .engine
                        .tree_for_space(space)
                        .is_some_and(|tree| tree.find_leaf(window.id).is_some())
                {
                    self.engine.remove_from_space(space, window.id);
                    changed = true;
                }
            }
            if self.engine.model().tree.find_leaf(window.id).is_none() {
                self.engine
                    .model_mut()
                    .tree
                    .insert(window.id, display.visible_frame);
                self.engine.model_mut().synchronize_focus_from_tree();
                changed = true;
            }
        }

        let current_tree_ids = self
            .engine
            .model()
            .tree
            .all_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        for window_id in current_tree_ids
            .difference(&current_ids)
            .copied()
            .collect::<Vec<_>>()
        {
            if !all_open_ids.contains(&window_id) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Fault,
                    "window in tree is no longer open",
                    fields,
                    BTreeMap::new(),
                ));
                self.engine.model_mut().tree.remove(window_id);
                self.engine.model_mut().synchronize_focus_from_tree();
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
                // The wider all-open read just named it. A single-window race is
                // not proof that ownership should be dropped.
                continue;
            };
            if live.is_hidden || live.is_minimized || live.is_full_screen {
                self.engine.model_mut().tree.remove(window_id);
                self.engine.model_mut().synchronize_focus_from_tree();
                changed = true;
                continue;
            }

            match self.desktop.spaces_of_window(window_id) {
                Ok(Some(spaces)) if !spaces.is_empty() && spaces.contains(&current_space) => {}
                Ok(Some(spaces)) => {
                    self.engine.model_mut().tree.remove(window_id);
                    self.engine.model_mut().synchronize_focus_from_tree();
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
                    self.engine.model_mut().tree.remove(window_id);
                    self.engine.model_mut().synchronize_focus_from_tree();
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

        let managed_ids = current_tree_ids
            .union(&current_ids)
            .copied()
            .collect::<Vec<_>>();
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
        let _ = writeln!(file, "{value}");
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
        FocusCommand, FocusOwner, LayoutConfig, LiveWindow, ManualReconcileOutcome, Point,
        ProcessId, ReadError, ReconcileGate, Rect, Rect as DomainRect, SnapshotTarget, SpaceId,
        SplitOrientation, StandIn, StandInContent, StandInPresenter, Window, WindowFactChange,
        WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowObservationFailure,
        WindowObserving, WindowReading, WindowWriteError, WindowWriting,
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
        activated: Vec<WindowId>,
        backdrop: Vec<Option<FocusBackdropPlacement>>,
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
            Ok(Vec::new())
        }
    }

    impl DisplayAndSpaceReading for TestDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            Ok(vec![DisplayInfo {
                id: DisplayId("test".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![self.0.borrow().space]),
                current_space: Some(self.0.borrow().space),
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
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
            Ok(())
        }

        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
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
    struct TestStandIns;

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
            activated: Vec::new(),
            backdrop: Vec::new(),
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
                Box::new(TestStandIns),
                Box::new(TestBackdrop(state.clone())),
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
            activated: Vec::new(),
            backdrop: Vec::new(),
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
            EngineUiPorts::new(Box::new(standins), Box::new(TestBackdrop(state.clone()))),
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
}
