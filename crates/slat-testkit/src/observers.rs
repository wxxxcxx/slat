use slat_core::ProcessId;
use slat_platform_api::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticsReporting, PointerEvent, PointerEventObserving,
    StageManagerObservation, StageManagerObserving, SystemEvent, SystemEventObserving,
    WindowObservationFailure, WindowObserving,
};
use std::cell::RefCell;
use std::rc::Rc;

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

    fn is_enabled(&self, level: slat_platform_api::DiagnosticLevel) -> bool {
        level != slat_platform_api::DiagnosticLevel::Debug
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
        _on_change: Option<Box<dyn FnMut(slat_platform_api::WindowFactChange)>>,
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
