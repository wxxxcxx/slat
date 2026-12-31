use super::proactive::{
    ApplicationRole, MAX_PROACTIVE_APPLICATIONS, ObservationTrigger, ProactiveAdmission,
    admit_proactive,
};
use super::shared::{
    FRONTENDS, NEXT_OBSERVER_ID, ObserverCommand, ObserverCommandState, ObserverFrontend,
    ObserverShared, drain_observer_events,
};
use super::worker::run_observer_worker;
use crate::accessibility;
use objc2::msg_send;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::NSArray;
use slat_platform_api::legacy::{
    ProcessId, ReadError, WindowFactChange, WindowId, WindowObservationFailure, WindowObserving,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

/// Production observer for the six window-level facts Slat renders.
pub struct SystemWindowObserver {
    pub(super) observer_id: u64,
    pub(super) shared: Arc<ObserverShared>,
    pub(super) tracked_pids: BTreeSet<ProcessId>,
    reported_failures: BTreeSet<ProcessId>,
    pub(super) generation: u64,
    worker: Option<JoinHandle<()>>,
}

impl Default for SystemWindowObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SystemWindowObserver {
    fn drop(&mut self) {
        FRONTENDS.with(|frontends| {
            frontends.borrow_mut().remove(&self.observer_id);
        });
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.shutdown = true;
            state.commands.push_back(ObserverCommand::Shutdown);
        }
        self.shared.signal_worker();
        if let Some(join) = self.worker.take() {
            let _ = join.join();
        }
    }
}

impl SystemWindowObserver {
    pub fn new() -> Self {
        let observer_id = NEXT_OBSERVER_ID.fetch_add(1, Ordering::Relaxed);
        let (event_tx, event_rx) = mpsc::channel();
        FRONTENDS.with(|frontends| {
            frontends.borrow_mut().insert(
                observer_id,
                ObserverFrontend {
                    receiver: event_rx,
                    on_change: Rc::new(RefCell::new(None)),
                },
            );
        });
        let shared = Arc::new(ObserverShared {
            state: Mutex::new(ObserverCommandState::default()),
            ready: Condvar::new(),
            event_tx,
            observer_id,
            focus_change: Mutex::new(None),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("slat-ax-observer".into())
            .spawn(move || run_observer_worker(worker_shared))
            .expect("AX observer CFRunLoop worker starts");

        {
            let state = shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _state = shared
                .ready
                .wait_while(state, |state| state.loop_handle.is_none())
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }

        Self {
            observer_id,
            shared,
            tracked_pids: BTreeSet::new(),
            reported_failures: BTreeSet::new(),
            generation: 0,
            worker: Some(worker),
        }
    }

    /// Confirms that AX resolves the supplied CGWindowID to the same AX window.
    pub fn verify_window_id(pid: ProcessId, window_id: WindowId) -> Result<bool, ReadError> {
        Ok(accessibility::locate_window(pid, window_id)?.is_some())
    }

    fn running_applications() -> Result<Vec<(ProcessId, ApplicationRole)>, String> {
        let workspace = NSWorkspace::sharedWorkspace();
        let applications: objc2::rc::Retained<NSArray<NSRunningApplication>> =
            unsafe { msg_send![&*workspace, runningApplications] };
        let mut applications_out = Vec::with_capacity(applications.count());
        for index in 0..applications.count() {
            let application = applications.objectAtIndex(index);
            let pid = application.processIdentifier();
            if !should_observe_application(pid) {
                continue;
            }
            let pid = ProcessId(pid);
            if applications_out.iter().any(|(seen, _)| *seen == pid) {
                continue;
            }
            let role = ApplicationRole::from_policy(application.activationPolicy());
            applications_out.push((pid, role));
        }
        Ok(applications_out)
    }

    fn running_application_role(pid: ProcessId) -> Option<ApplicationRole> {
        let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid.0)?;
        Some(ApplicationRole::from_policy(application.activationPolicy()))
    }

    fn drain_background_failures(&mut self) -> Vec<WindowObservationFailure> {
        let (pending, failed_pids) = {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let pending = std::mem::take(&mut state.pending_failures);
            let failed_pids = std::mem::take(&mut state.failed_pids);
            (pending, failed_pids)
        };
        for pid in failed_pids {
            self.tracked_pids.remove(&pid);
        }
        let mut failures = Vec::new();
        for (pid, reason) in pending {
            if self.reported_failures.insert(pid) {
                failures.push(WindowObservationFailure::new(pid, reason));
            }
        }
        failures
    }

    fn queue_observe(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        let mut failures = self.drain_background_failures();
        let granted = accessibility::accessibility_granted();
        let mut new_pids = Vec::new();
        for pid in pids {
            if self.tracked_pids.contains(pid) {
                continue;
            }
            if !granted {
                if self.reported_failures.insert(*pid) {
                    failures.push(WindowObservationFailure::new(
                        *pid,
                        "Accessibility permission is not granted",
                    ));
                }
                continue;
            }
            self.tracked_pids.insert(*pid);
            self.reported_failures.remove(pid);
            new_pids.push(*pid);
        }
        if !new_pids.is_empty() {
            self.shared.enqueue(ObserverCommand::Observe {
                generation: self.generation,
                pids: new_pids,
                emit_existing: false,
            });
        }
        failures
    }

    /// Queue observation for applications that do not own a managed window yet.
    ///
    /// The scope and budget rules are decided synchronously so a refused
    /// application is diagnosed on this call instead of disappearing into the
    /// worker queue. `emit_existing` tells the worker to report windows the
    /// application already had when the observer attached.
    fn queue_proactive(
        &mut self,
        candidates: &[(ProcessId, ApplicationRole)],
        trigger: ObservationTrigger,
        emit_existing: bool,
    ) -> Vec<WindowObservationFailure> {
        let mut failures = self.drain_background_failures();
        let granted = accessibility::accessibility_granted();
        let mut observed = self.tracked_pids.len();
        let mut new_pids = Vec::new();
        let mut limited = None;
        for (pid, role) in candidates {
            match admit_proactive(
                trigger,
                *role,
                self.tracked_pids.contains(pid),
                observed,
                MAX_PROACTIVE_APPLICATIONS,
            ) {
                ProactiveAdmission::Observe => {
                    if !granted {
                        if self.reported_failures.insert(*pid) {
                            failures.push(WindowObservationFailure::new(
                                *pid,
                                "Accessibility permission is not granted",
                            ));
                        }
                        continue;
                    }
                    self.tracked_pids.insert(*pid);
                    self.reported_failures.remove(pid);
                    new_pids.push(*pid);
                    observed += 1;
                }
                ProactiveAdmission::AlreadyTracked | ProactiveAdmission::OutOfScope => {}
                ProactiveAdmission::LimitReached => {
                    limited.get_or_insert(*pid);
                }
            }
        }
        if !new_pids.is_empty() {
            self.shared.enqueue(ObserverCommand::Observe {
                generation: self.generation,
                pids: new_pids,
                emit_existing,
            });
        }
        if let Some(pid) = limited
            && self.reported_failures.insert(pid)
        {
            failures.push(WindowObservationFailure::new(
                pid,
                format!(
                    "AX window observation is capped at {MAX_PROACTIVE_APPLICATIONS} applications; \
                     this application falls back to the session window set poll"
                ),
            ));
        }
        failures
    }
}

impl WindowObserving for SystemWindowObserver {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(WindowFactChange)>>) {
        FRONTENDS.with(|frontends| {
            if let Some(frontend) = frontends.borrow().get(&self.observer_id) {
                *frontend.on_change.borrow_mut() = on_change;
            }
        });
    }

    fn set_on_focus_change(&mut self, on_change: Option<Box<dyn FnMut() + Send>>) {
        *self
            .shared
            .focus_change
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = on_change;
    }

    fn start(&mut self) -> Vec<WindowObservationFailure> {
        match Self::running_applications() {
            Ok(applications) => {
                self.queue_proactive(&applications, ObservationTrigger::Startup, false)
            }
            Err(reason) => vec![WindowObservationFailure::new(ProcessId(-1), reason)],
        }
    }

    fn stop(&mut self) {
        self.generation += 1;
        self.tracked_pids.clear();
        self.reported_failures.clear();
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.generation = self.generation;
            state.pending_failures.clear();
            state.failed_pids.clear();
            state.commands.push_back(ObserverCommand::Stop {
                generation: self.generation,
            });
        }
        self.shared.signal_worker();
        drain_observer_events(self.observer_id);
    }

    fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        self.queue_observe(pids)
    }

    fn observe_application_event(&mut self, pid: ProcessId) -> Vec<WindowObservationFailure> {
        // A PID named by a launch notification usually resolves to its
        // `NSRunningApplication` immediately. When it does not, observing is
        // still the right guess: AX reports the real failure and the engine
        // diagnoses the polling fallback, whereas skipping the attempt would
        // silently lose the first-window fast path.
        let role = Self::running_application_role(pid).unwrap_or(ApplicationRole::Regular);
        self.queue_proactive(&[(pid, role)], ObservationTrigger::LaunchOrActivation, true)
    }

    fn reregister_windows(&mut self) {
        let pids = self.tracked_pids.iter().copied().collect::<Vec<_>>();
        if pids.is_empty() {
            return;
        }
        self.shared.enqueue_reregister(self.generation, pids);
    }

    fn remove_application(&mut self, pid: ProcessId) {
        self.tracked_pids.remove(&pid);
        self.reported_failures.remove(&pid);
        self.shared.enqueue(ObserverCommand::Remove {
            generation: self.generation,
            pid,
        });
    }

    fn observed_application_count(&self) -> usize {
        self.tracked_pids.len()
    }
}

pub(super) fn should_observe_application(pid: i32) -> bool {
    pid > 0 && pid != std::process::id() as i32
}
