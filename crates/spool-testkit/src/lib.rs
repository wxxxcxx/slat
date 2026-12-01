#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Reusable deterministic ports and scripted desktop scenarios for Spool tests.

#![forbid(unsafe_code)]

use spool_domain::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayId,
    DisplayInfo, LiveWindow, PermissionReading, PermissionStatus, PointerEvent,
    PointerEventObserving, PointerReading, PointerWriting, ProcessId, ReadError, Rect, SpaceId,
    SpaceInfo, SpaceSwitchOutcome, SpaceSwitching, SpaceType, StageManagerObservation,
    StageManagerObserving, SystemEvent, SystemEventObserving, Window, WindowFilterOptions,
    WindowId, WindowLimits, WindowObservationFailure, WindowObserving, WindowReading,
    WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct ScriptedDesktopState {
    pub permissions: PermissionStatus,
    pub windows: Vec<LiveWindow>,
    pub window_spaces: BTreeMap<WindowId, Vec<SpaceId>>,
    pub limits: BTreeMap<WindowId, WindowLimits>,
    /// Per-pid application bundle facts. A pid with no entry answers
    /// `Ok(None)`: the scripted application has no bundle identifier. Insert
    /// `Err` to script an unreadable fact (rules stay unresolved that pass).
    pub bundle_ids: BTreeMap<ProcessId, Result<Option<String>, ReadError>>,
    /// One outcome per `move_windows_to_space` call, consumed in order; the
    /// call after the script runs out answers `Dispatched`. With the default
    /// empty script every move dispatches and no membership changes on its
    /// own, so a test can read back "not yet confirmed" first and then set
    /// `window_spaces` itself.
    pub move_space_outcomes: std::collections::VecDeque<WindowSpaceMoveOutcome>,
    /// Every Space move this desktop was asked to perform, in order.
    pub space_moves: Vec<(Vec<WindowId>, SpaceId)>,
    /// When true, a dispatched move immediately rewrites `window_spaces` to
    /// the target, as the platform eventually would.
    pub move_applies_membership: bool,
    /// Windows whose live Space membership read fails, for the "readback
    /// unreadable" branch.
    pub unreadable_window_spaces: std::collections::BTreeSet<WindowId>,
    /// Windows whose live fact read fails, for the "window facts unreadable"
    /// branch.
    pub unreadable_live_windows: std::collections::BTreeSet<WindowId>,
    /// The WindowServer's frame per window, injected to make the compositor's
    /// truth agree with — or contradict — the frame the scripted AX snapshot
    /// reports. A window with no entry answers `None`: the compositor is
    /// unreadable, the same default the production fake falls back to.
    pub window_server_frames: BTreeMap<WindowId, Rect>,
    /// One outcome per `switch_space` call, consumed in order; the call after
    /// the script runs out answers `Switched`.
    pub space_switch_outcomes: std::collections::VecDeque<SpaceSwitchOutcome>,
    /// Transition modes passed to `switch_space`, in call order.
    pub space_switch_modes: Vec<spool_domain::SpaceSwitchAnimation>,
    /// In-flight origins passed to `switch_space`, in call order.
    pub space_switch_origins: Vec<Option<SpaceId>>,
    /// Stretch durations passed to `switch_space`, in call order (milliseconds).
    pub space_switch_durations_ms: Vec<u32>,
    /// When true the display-scoped `windows` query ignores Space membership,
    /// like a platform adapter that enumerates every window and leaves the
    /// Space decision to the caller.
    pub ignore_display_space_filter: bool,
    pub displays: Vec<DisplayInfo>,
    pub current_space: SpaceId,
    pub pointer: spool_domain::Point,
    pub layer_order: Vec<WindowId>,
    pub focused: Option<LiveWindow>,
    pub reads: usize,
}

impl Default for ScriptedDesktopState {
    fn default() -> Self {
        Self {
            permissions: PermissionStatus {
                accessibility_granted: true,
                screen_capture_granted: true,
            },
            windows: Vec::new(),
            window_spaces: BTreeMap::new(),
            limits: BTreeMap::new(),
            bundle_ids: BTreeMap::new(),
            move_space_outcomes: std::collections::VecDeque::new(),
            space_moves: Vec::new(),
            move_applies_membership: false,
            unreadable_window_spaces: std::collections::BTreeSet::new(),
            unreadable_live_windows: std::collections::BTreeSet::new(),
            window_server_frames: BTreeMap::new(),
            space_switch_outcomes: std::collections::VecDeque::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            ignore_display_space_filter: false,
            displays: vec![DisplayInfo {
                id: DisplayId("scripted-display".into()),
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![
                    SpaceInfo {
                        id: SpaceId(1),
                        kind: SpaceType::UserDesktop,
                    },
                    SpaceInfo {
                        id: SpaceId(2),
                        kind: SpaceType::UserDesktop,
                    },
                ]),
                current_space: Some(SpaceId(1)),
                name: "Scripted Display".into(),
                is_active: true,
            }],
            current_space: SpaceId(1),
            pointer: spool_domain::Point::new(0.0, 0.0),
            layer_order: Vec::new(),
            focused: None,
            reads: 0,
        }
    }
}

#[derive(Clone, Default)]
pub struct ScriptedDesktop(Rc<RefCell<ScriptedDesktopState>>);

impl ScriptedDesktop {
    pub fn new(state: ScriptedDesktopState) -> Self {
        Self(Rc::new(RefCell::new(state)))
    }

    pub fn state(&self) -> Rc<RefCell<ScriptedDesktopState>> {
        Rc::clone(&self.0)
    }
}

impl PermissionReading for ScriptedDesktop {
    fn permissions(&self) -> PermissionStatus {
        self.0.borrow().permissions
    }
}

impl WindowReading for ScriptedDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        let mut state = self.0.borrow_mut();
        state.reads += 1;
        let display_space = display.and_then(|display_id| {
            state
                .displays
                .iter()
                .find(|candidate| &candidate.id == display_id)
                .and_then(|candidate| candidate.current_space)
        });
        Ok(state
            .windows
            .iter()
            .filter(|window| {
                filter.allows_metadata(&window.window, ProcessId(i32::MAX))
                    && (state.ignore_display_space_filter
                        || display_space.is_none_or(|space| {
                            state
                                .window_spaces
                                .get(&window.id())
                                .is_none_or(|spaces| spaces.contains(&space))
                        }))
            })
            .map(|window| window.window.clone())
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let state = self.0.borrow();
        if state.unreadable_live_windows.contains(&window_id) {
            return Err(ReadError::Timeout("live_window".into()));
        }
        Ok(state
            .windows
            .iter()
            .find(|window| window.id() == window_id)
            .cloned())
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Ok(self
            .0
            .borrow()
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or_else(WindowLimits::unconstrained))
    }

    fn application_bundle_id(&self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        self.0
            .borrow()
            .bundle_ids
            .get(&pid)
            .cloned()
            .unwrap_or(Ok(None))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(self.0.borrow().focused.clone())
    }

    fn window_ids_at(&self, _point: spool_domain::Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(self.0.borrow().layer_order.clone())
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.0
            .borrow()
            .window_server_frames
            .get(&window_id)
            .copied()
    }
}

impl PointerWriting for ScriptedDesktop {
    fn warp_pointer(&self, point: spool_domain::Point) -> Result<(), ReadError> {
        self.0.borrow_mut().pointer = point;
        Ok(())
    }
}

impl SpaceSwitching for ScriptedDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: spool_domain::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let mut state = self.0.borrow_mut();
        state.space_switch_origins.push(origin);
        state.space_switch_modes.push(mode);
        state.space_switch_durations_ms.push(duration_ms);
        let outcome = state
            .space_switch_outcomes
            .pop_front()
            .unwrap_or(SpaceSwitchOutcome::Switched);
        if outcome != SpaceSwitchOutcome::Switched && outcome != SpaceSwitchOutcome::Noop {
            return outcome;
        }
        if let Some(target) = state
            .displays
            .iter_mut()
            .find(|candidate| &candidate.id == display)
        {
            target.current_space = Some(space);
        }
        state.current_space = space;
        outcome
    }
}

impl WindowSpaceMoving for ScriptedDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let mut state = self.0.borrow_mut();
        state.space_moves.push((window_ids.to_vec(), space));
        let outcome = state
            .move_space_outcomes
            .pop_front()
            .unwrap_or(WindowSpaceMoveOutcome::Dispatched);
        if outcome == WindowSpaceMoveOutcome::Dispatched && state.move_applies_membership {
            for window_id in window_ids {
                state.window_spaces.insert(*window_id, vec![space]);
            }
        }
        outcome
    }
}

impl DisplayAndSpaceReading for ScriptedDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        Ok(self.0.borrow().displays.clone())
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| {
                candidate
                    .spaces
                    .as_ref()
                    .map(|spaces| spaces.iter().map(|space| space.id).collect())
            }))
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| candidate.current_space))
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .map(|candidate| candidate.menu_bar_height))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().current_space))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let state = self.0.borrow();
        if state.unreadable_window_spaces.contains(&window_id) {
            return Err(ReadError::Timeout("spaces_of_window".into()));
        }
        Ok(Some(
            state
                .window_spaces
                .get(&window_id)
                .cloned()
                .unwrap_or_else(|| vec![state.current_space]),
        ))
    }
}

impl PointerReading for ScriptedDesktop {
    fn pointer_location(&self) -> Result<spool_domain::Point, ReadError> {
        Ok(self.0.borrow().pointer)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedWrite {
    pub window_id: WindowId,
    pub frame: Option<Rect>,
    pub kind: ScriptedWriteKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptedWriteKind {
    Place,
    Park,
    /// A placement through the bounded off-Space locator: the window belongs
    /// to a Space `AXWindows` does not list (ticket 06 landings and restores).
    OffSpacePlace,
    Raise,
    Activate,
    Minimize,
    EnterFullscreen,
}

#[derive(Clone, Default)]
pub struct ScriptedWindowWriter {
    writes: Rc<RefCell<Vec<ScriptedWrite>>>,
    reject: Rc<RefCell<Option<WindowId>>>,
    /// Windows whose on-screen lookup fails the way `AXWindows` fails for a
    /// background Space: `place` answers `WindowNotFound` while the off-Space
    /// locator still reaches them. Ticket 07's canceled-gesture restore uses
    /// this to prove the off-Space fallback, not to simulate a refused write.
    off_visible_space: Rc<RefCell<std::collections::BTreeSet<WindowId>>>,
    desktop: Option<ScriptedDesktop>,
}

impl ScriptedWindowWriter {
    fn attached_to(desktop: ScriptedDesktop) -> Self {
        Self {
            desktop: Some(desktop),
            ..Self::default()
        }
    }

    pub fn writes(&self) -> Rc<RefCell<Vec<ScriptedWrite>>> {
        Rc::clone(&self.writes)
    }

    pub fn reject_window(&self, window_id: WindowId) {
        *self.reject.borrow_mut() = Some(window_id);
    }

    /// Clears the scripted refusal so later writes are accepted again: the
    /// failure-path tests use it to let a following reconcile converge.
    pub fn clear_rejection(&self) {
        *self.reject.borrow_mut() = None;
    }

    /// Makes `place` answer `WindowNotFound` for `window_id` — the fact
    /// `AXWindows` reports for a window on a Space the displays do not show —
    /// while the off-Space locator still reaches it. `park` and the off-Space
    /// legs are unaffected.
    pub fn hide_from_visible_space(&self, window_id: WindowId) {
        self.off_visible_space.borrow_mut().insert(window_id);
    }

    pub fn show_in_visible_space(&self, window_id: WindowId) {
        self.off_visible_space.borrow_mut().remove(&window_id);
    }

    fn record(
        &self,
        window_id: WindowId,
        frame: Option<Rect>,
        kind: ScriptedWriteKind,
    ) -> Result<(), WindowWriteError> {
        if *self.reject.borrow() == Some(window_id) {
            return Err(WindowWriteError::Platform("scripted refusal".into()));
        }
        self.writes.borrow_mut().push(ScriptedWrite {
            window_id,
            frame,
            kind,
        });
        if let (Some(desktop), Some(frame)) = (&self.desktop, frame)
            && let Some(window) = desktop
                .state()
                .borrow_mut()
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
        {
            window.frame = Some(frame);
        }
        Ok(())
    }
}

impl WindowWriting for ScriptedWindowWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.off_visible_space.borrow().contains(&window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        self.record(window_id, Some(frame), ScriptedWriteKind::Place)
    }

    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.record(window_id, Some(frame), ScriptedWriteKind::Park)
    }

    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.park(window_id, frame)
    }

    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.record(window_id, Some(frame), ScriptedWriteKind::OffSpacePlace)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Raise)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Activate)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::Minimize)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.record(window_id, None, ScriptedWriteKind::EnterFullscreen)
    }
}

#[derive(Clone)]
pub struct RecordingDiagnostics {
    category: DiagnosticCategory,
    events: Rc<RefCell<Vec<DiagnosticEvent>>>,
}

impl Default for RecordingDiagnostics {
    fn default() -> Self {
        Self::new(DiagnosticCategory::Diagnostics)
    }
}

impl RecordingDiagnostics {
    pub fn new(category: DiagnosticCategory) -> Self {
        Self {
            category,
            events: Rc::default(),
        }
    }

    pub fn events(&self) -> Rc<RefCell<Vec<DiagnosticEvent>>> {
        Rc::clone(&self.events)
    }
}

impl DiagnosticsReporting for RecordingDiagnostics {
    fn category(&self) -> DiagnosticCategory {
        self.category
    }

    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.events.borrow_mut().push(event);
    }
}

#[derive(Clone, Default)]
pub struct FakeSystemEvents {
    events: Rc<RefCell<Vec<SystemEvent>>>,
    started: Rc<RefCell<bool>>,
}

impl FakeSystemEvents {
    pub fn events(&self) -> Rc<RefCell<Vec<SystemEvent>>> {
        Rc::clone(&self.events)
    }
}

impl SystemEventObserving for FakeSystemEvents {
    fn set_on_event(&mut self, _on_event: Option<Box<dyn FnMut(SystemEvent)>>) {}

    fn start(&mut self) -> Result<(), String> {
        *self.started.borrow_mut() = true;
        Ok(())
    }

    fn stop(&mut self) {
        *self.started.borrow_mut() = false;
    }
}

#[derive(Clone, Default)]
pub struct FakePointerInput {
    started: Rc<RefCell<bool>>,
}

#[derive(Clone)]
pub struct FakeStageManager {
    state: Rc<RefCell<Result<bool, String>>>,
    on_change: StageManagerCallback,
    started: Rc<RefCell<bool>>,
}

type StageManagerCallback = Rc<RefCell<Option<Box<dyn FnMut(StageManagerObservation)>>>>;

impl Default for FakeStageManager {
    fn default() -> Self {
        Self {
            state: Rc::new(RefCell::new(Ok(false))),
            on_change: Rc::new(RefCell::new(None)),
            started: Rc::new(RefCell::new(false)),
        }
    }
}

impl FakeStageManager {
    pub fn set_state(&self, state: Result<bool, String>) {
        *self.state.borrow_mut() = state;
    }

    pub fn emit_current(&self) {
        let observation = match self.state.borrow().clone() {
            Ok(enabled) => StageManagerObservation::Enabled(enabled),
            Err(reason) => StageManagerObservation::Failed(reason),
        };
        if let Some(on_change) = self.on_change.borrow_mut().as_mut() {
            on_change(observation);
        }
    }
}

impl StageManagerObserving for FakeStageManager {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(StageManagerObservation)>>) {
        *self.on_change.borrow_mut() = on_change;
    }

    fn read(&self) -> Result<bool, String> {
        self.state.borrow().clone()
    }

    fn start(&mut self) -> Result<(), String> {
        *self.started.borrow_mut() = true;
        Ok(())
    }

    fn stop(&mut self) {
        *self.started.borrow_mut() = false;
    }
}

impl PointerEventObserving for FakePointerInput {
    fn set_on_pointer_event(&mut self, _on_event: Option<Box<dyn FnMut(PointerEvent)>>) {}

    fn start(&mut self) {
        *self.started.borrow_mut() = true;
    }

    fn stop(&mut self) {
        *self.started.borrow_mut() = false;
    }
}

#[derive(Clone, Default)]
pub struct FakeWindowObserver {
    reregisters: std::rc::Rc<std::cell::RefCell<usize>>,
}

impl FakeWindowObserver {
    /// How many times the active Space asked to re-enumerate observed windows.
    pub fn reregister_count(&self) -> usize {
        *self.reregisters.borrow()
    }
}

impl WindowObserving for FakeWindowObserver {
    fn set_on_change(
        &mut self,
        _on_change: Option<Box<dyn FnMut(spool_domain::WindowFactChange)>>,
    ) {
    }

    fn start(&mut self) -> Vec<WindowObservationFailure> {
        Vec::new()
    }

    fn stop(&mut self) {}

    fn observe_applications(&mut self, _pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        Vec::new()
    }

    fn remove_application(&mut self, _pid: ProcessId) {}

    fn observed_application_count(&self) -> usize {
        0
    }

    fn reregister_windows(&mut self) {
        *self.reregisters.borrow_mut() += 1;
    }
}

/// Deterministic world shared by port-level tests and RPC parity harnesses.
pub struct ScriptedScenario {
    pub desktop: ScriptedDesktop,
    pub writer: ScriptedWindowWriter,
    pub diagnostics: RecordingDiagnostics,
    pub events: FakeSystemEvents,
    pub pointer: FakePointerInput,
    pub stage_manager: FakeStageManager,
    pub observer: FakeWindowObserver,
}

impl Default for ScriptedScenario {
    fn default() -> Self {
        let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
        Self {
            writer: ScriptedWindowWriter::attached_to(desktop.clone()),
            desktop,
            diagnostics: RecordingDiagnostics::new(DiagnosticCategory::Engine),
            events: FakeSystemEvents::default(),
            pointer: FakePointerInput::default(),
            stage_manager: FakeStageManager::default(),
            observer: FakeWindowObserver::default(),
        }
    }
}

/// Minimal parity harness for comparing two independently produced outcomes.
pub struct ParityHarness;

impl ParityHarness {
    pub fn compare<T, F, G>(&self, left: F, right: G) -> Result<T, String>
    where
        T: PartialEq + std::fmt::Debug,
        F: FnOnce() -> T,
        G: FnOnce() -> T,
    {
        let left = left();
        let right = right();
        if left == right {
            Ok(left)
        } else {
            Err(format!("outcome mismatch: {left:?} != {right:?}"))
        }
    }
}

/// Compare two values without prescribing how either side is produced.
pub fn assert_parity<T: PartialEq + std::fmt::Debug>(left: &T, right: &T) {
    assert_eq!(left, right);
}

#[cfg(test)]
mod tests {
    use super::{
        FakeStageManager, ParityHarness, ScriptedDesktop, ScriptedDesktopState,
        ScriptedWindowWriter,
    };
    use spool_domain::{
        Rect, StageManagerObservation, StageManagerObserving, WindowId, WindowWriting,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn scripted_ports_record_observable_desktop_and_write_facts() {
        let desktop = ScriptedDesktop::new(ScriptedDesktopState::default());
        let state = desktop.state();
        state.borrow_mut().layer_order = vec![WindowId(4)];
        assert_eq!(
            spool_domain::WindowReading::window_ids_at(
                &desktop,
                spool_domain::Point::new(0.0, 0.0)
            )
            .unwrap(),
            vec![WindowId(4)]
        );

        let writer = ScriptedWindowWriter::default();
        writer
            .place(WindowId(4), Rect::new(1.0, 2.0, 3.0, 4.0), true)
            .unwrap();
        writer.enter_fullscreen(WindowId(4)).unwrap();
        assert_eq!(writer.writes().borrow().len(), 2);
        assert_eq!(
            writer.writes().borrow()[1].kind,
            super::ScriptedWriteKind::EnterFullscreen
        );
        assert_eq!(ParityHarness.compare(|| 7, || 7).unwrap(), 7);
    }

    #[test]
    fn fake_stage_manager_pushes_read_and_failed_facts_through_the_same_port() {
        let mut stage_manager = FakeStageManager::default();
        let observations = Rc::new(RefCell::new(Vec::new()));
        let output = Rc::clone(&observations);
        stage_manager.set_on_change(Some(Box::new(move |observation| {
            output.borrow_mut().push(observation);
        })));
        assert_eq!(stage_manager.read(), Ok(false));

        stage_manager.set_state(Ok(true));
        stage_manager.emit_current();
        stage_manager.set_state(Err("defaults unavailable".into()));
        stage_manager.emit_current();

        assert_eq!(
            observations.borrow().as_slice(),
            &[
                StageManagerObservation::Enabled(true),
                StageManagerObservation::Failed("defaults unavailable".into()),
            ]
        );
    }
}
