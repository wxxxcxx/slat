use super::*;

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

    fn observe_application_event(&mut self, pid: ProcessId) -> Vec<WindowObservationFailure> {
        self.event_calls.borrow_mut().push(pid);
        self.event_failures
            .borrow()
            .get(&pid)
            .map(|reason| vec![WindowObservationFailure::new(pid, reason.clone())])
            .unwrap_or_default()
    }

    fn remove_application(&mut self, _pid: ProcessId) {}

    fn observed_application_count(&self) -> usize {
        0
    }

    fn reregister_windows(&mut self) {
        *self.reregisters.borrow_mut() += 1;
    }
}

#[derive(Clone)]
pub(crate) struct TestDiagnostics(
    pub(crate) Rc<RefCell<Vec<DiagnosticEvent>>>,
    pub(crate) slat_platform_api::legacy::DiagnosticCategory,
);
