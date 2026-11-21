//! AppKit/ApplicationServices push observation adapters.

use crate::accessibility;
use objc2::msg_send;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{
    CFRetained, CFRunLoop, CFRunLoopSource, CFString, kCFRunLoopCommonModes,
};
use objc2_foundation::NSArray;
use spool_domain::{
    ProcessId, ReadError, WindowFactChange, WindowId, WindowObservationFailure, WindowObserving,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};

const WINDOW_CREATED: &str = "AXWindowCreated";
const WINDOW_MOVED: &str = "AXWindowMoved";
const WINDOW_RESIZED: &str = "AXWindowResized";
const WINDOW_MINIATURIZED: &str = "AXWindowMiniaturized";
const WINDOW_DEMINIATURIZED: &str = "AXWindowDeminiaturized";
const WINDOW_DESTROYED: &str = "AXUIElementDestroyed";

unsafe extern "C" {
    fn CFHash(value: *const c_void) -> usize;
}

struct ObserverContext {
    pid: ProcessId,
    runtime: Weak<RefCell<ObserverRuntime>>,
}

struct ApplicationObservation {
    _observer: CFRetained<AXObserver>,
    source: CFRetained<CFRunLoopSource>,
    windows: BTreeMap<usize, WindowId>,
    context: Box<ObserverContext>,
    context_pointer: *mut c_void,
}

impl ApplicationObservation {
    fn replaces_context_pointer(&mut self) {
        self.context_pointer = (&*self.context as *const ObserverContext).cast_mut().cast();
    }
}

impl Drop for ApplicationObservation {
    fn drop(&mut self) {
        if let Some(run_loop) = CFRunLoop::main() {
            run_loop.remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        }
    }
}

struct ObserverRuntime {
    on_change: Option<Box<dyn FnMut(WindowFactChange)>>,
    observations: BTreeMap<ProcessId, ApplicationObservation>,
    reported_failures: BTreeSet<ProcessId>,
    pending_failures: BTreeMap<ProcessId, String>,
}

impl ObserverRuntime {
    fn emit(&mut self, change: WindowFactChange) {
        if let Some(callback) = self.on_change.as_mut() {
            callback(change);
        }
    }

    fn register_windows(&mut self, pid: ProcessId) -> Result<Vec<WindowId>, String> {
        let Some(mut observation) = self.observations.remove(&pid) else {
            return Err(format!("application {pid:?} is not observed"));
        };
        let result = self.register_windows_in(&mut observation);
        self.observations.insert(pid, observation);
        result
    }

    fn register_windows_in(
        &mut self,
        observation: &mut ApplicationObservation,
    ) -> Result<Vec<WindowId>, String> {
        let elements = accessibility::window_elements(observation.context.pid)
            .map_err(|error| error.to_string())?;
        let mut appeared = Vec::new();
        for element in elements {
            let Ok(facts) = accessibility::read_facts(&element) else {
                continue;
            };
            if !is_observable_window(&facts) {
                continue;
            }
            let Some(window_id) =
                accessibility::window_id_of(&element).map_err(|error| error.to_string())?
            else {
                continue;
            };
            let key = element_key(&element);
            if observation.windows.insert(key, window_id).is_none() {
                appeared.push(window_id);
            }
            for name in [
                WINDOW_MOVED,
                WINDOW_RESIZED,
                WINDOW_MINIATURIZED,
                WINDOW_DEMINIATURIZED,
                WINDOW_DESTROYED,
            ] {
                add_notification(
                    &observation._observer,
                    &element,
                    name,
                    observation.context_pointer,
                )?;
            }
        }
        Ok(appeared)
    }

    fn receive(
        &mut self,
        pid: ProcessId,
        name: String,
        window_id: Option<WindowId>,
        element_key: usize,
    ) {
        let Some(observation) = self.observations.get(&pid) else {
            return;
        };

        match name.as_str() {
            WINDOW_CREATED => match self.register_windows(pid) {
                Ok(appeared) => {
                    for window_id in appeared {
                        self.emit(WindowFactChange::Appeared(window_id));
                    }
                }
                Err(reason) => {
                    self.pending_failures.insert(pid, reason);
                }
            },
            WINDOW_MOVED => {
                if let Some(window_id) = window_id {
                    self.emit(WindowFactChange::Moved(window_id));
                }
            }
            WINDOW_RESIZED => {
                if let Some(window_id) = window_id {
                    self.emit(WindowFactChange::Resized(window_id));
                }
            }
            WINDOW_MINIATURIZED => {
                if let Some(window_id) = window_id {
                    self.emit(WindowFactChange::Minimized(window_id));
                }
            }
            WINDOW_DEMINIATURIZED => {
                if let Some(window_id) = window_id {
                    self.emit(WindowFactChange::Restored(window_id));
                }
            }
            WINDOW_DESTROYED => {
                let mapped = observation.windows.get(&element_key).copied();
                if let Some(observation) = self.observations.get_mut(&pid) {
                    observation.windows.remove(&element_key);
                }
                if let Some(window_id) = window_id.or(mapped) {
                    self.emit(WindowFactChange::Vanished(window_id));
                }
            }
            _ => {}
        }
    }
}

/// Production observer for the six window-level facts Spool renders.
pub struct SystemWindowObserver {
    runtime: Rc<RefCell<ObserverRuntime>>,
}

impl Default for SystemWindowObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemWindowObserver {
    pub fn new() -> Self {
        Self {
            runtime: Rc::new(RefCell::new(ObserverRuntime {
                on_change: None,
                observations: BTreeMap::new(),
                reported_failures: BTreeSet::new(),
                pending_failures: BTreeMap::new(),
            })),
        }
    }

    /// Confirms that AX resolves the supplied CGWindowID to the same AX window.
    pub fn verify_window_id(pid: ProcessId, window_id: WindowId) -> Result<bool, ReadError> {
        Ok(accessibility::locate_window(pid, window_id)?.is_some())
    }

    fn running_application_pids() -> Result<Vec<ProcessId>, String> {
        let workspace = NSWorkspace::sharedWorkspace();
        let applications: objc2::rc::Retained<NSArray<NSRunningApplication>> =
            unsafe { msg_send![&*workspace, runningApplications] };
        let mut pids = Vec::with_capacity(applications.count());
        for index in 0..applications.count() {
            let application = applications.objectAtIndex(index);
            let pid = application.processIdentifier();
            if should_observe_application(pid) {
                let pid = ProcessId(pid);
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
        Ok(pids)
    }

    fn observe_one(&mut self, pid: ProcessId) -> Result<(), String> {
        if self.runtime.borrow().observations.contains_key(&pid) {
            return self.runtime.borrow_mut().register_windows(pid).map(|_| ());
        }
        if !accessibility::accessibility_granted() {
            return Err("Accessibility permission is not granted".into());
        }

        let application = accessibility::application_element(pid);
        let mut raw: *mut AXObserver = ptr::null_mut();
        let error = unsafe { AXObserver::create(pid.0, Some(ax_changed), NonNull::from(&mut raw)) };
        if error != AXError::Success {
            return Err(format!("AXObserverCreate failed with AXError({})", error.0));
        }
        let observer = NonNull::new(raw)
            .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
            .ok_or_else(|| "AXObserverCreate returned null".to_string())?;
        let source = unsafe { observer.run_loop_source() };
        let Some(run_loop) = CFRunLoop::main() else {
            return Err("main CFRunLoop is unavailable".into());
        };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });

        let context = Box::new(ObserverContext {
            pid,
            runtime: Rc::downgrade(&self.runtime),
        });
        let mut observation = ApplicationObservation {
            _observer: observer,
            source,
            windows: BTreeMap::new(),
            context,
            context_pointer: ptr::null_mut(),
        };
        observation.replaces_context_pointer();
        add_notification(
            &observation._observer,
            &application,
            WINDOW_CREATED,
            observation.context_pointer,
        )?;
        self.runtime
            .borrow_mut()
            .observations
            .insert(pid, observation);
        self.runtime.borrow_mut().register_windows(pid).map(|_| ())
    }
}

impl WindowObserving for SystemWindowObserver {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(WindowFactChange)>>) {
        self.runtime.borrow_mut().on_change = on_change;
    }

    fn start(&mut self) -> Vec<WindowObservationFailure> {
        match Self::running_application_pids() {
            Ok(pids) => self.observe_applications(&pids),
            Err(reason) => vec![WindowObservationFailure::new(ProcessId(-1), reason)],
        }
    }

    fn stop(&mut self) {
        self.runtime.borrow_mut().observations.clear();
        self.runtime.borrow_mut().reported_failures.clear();
        self.runtime.borrow_mut().pending_failures.clear();
    }

    fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        let mut failures = Vec::new();
        for pid in pids {
            let pending = self.runtime.borrow_mut().pending_failures.remove(pid);
            let result = pending.map(Err).unwrap_or_else(|| self.observe_one(*pid));
            match result {
                Ok(()) => {
                    self.runtime.borrow_mut().reported_failures.remove(pid);
                }
                Err(reason) => {
                    let is_new = self.runtime.borrow_mut().reported_failures.insert(*pid);
                    if is_new {
                        failures.push(WindowObservationFailure::new(*pid, reason));
                    }
                }
            }
        }
        failures
    }

    fn remove_application(&mut self, pid: ProcessId) {
        self.runtime.borrow_mut().observations.remove(&pid);
        self.runtime.borrow_mut().reported_failures.remove(&pid);
        self.runtime.borrow_mut().pending_failures.remove(&pid);
    }

    fn observed_application_count(&self) -> usize {
        self.runtime.borrow().observations.len()
    }
}

fn is_observable_window(facts: &accessibility::AXWindowFacts) -> bool {
    facts
        .subrole
        .as_deref()
        .is_some_and(|subrole| subrole.ends_with("StandardWindow"))
        && facts.is_resizable
        && facts.has_titlebar
}

fn should_observe_application(pid: i32) -> bool {
    pid > 0 && pid != std::process::id() as i32
}

fn add_notification(
    observer: &AXObserver,
    element: &AXUIElement,
    name: &str,
    context: *mut c_void,
) -> Result<(), String> {
    let error = unsafe { observer.add_notification(element, &CFString::from_str(name), context) };
    if error == AXError::Success || error == AXError::NotificationAlreadyRegistered {
        Ok(())
    } else {
        Err(format!(
            "AXObserverAddNotification({name}) failed with AXError({})",
            error.0
        ))
    }
}

fn element_key(element: &AXUIElement) -> usize {
    unsafe { CFHash((element as *const AXUIElement).cast()) }
}

unsafe extern "C-unwind" fn ax_changed(
    _observer: NonNull<AXObserver>,
    element: NonNull<AXUIElement>,
    notification: NonNull<CFString>,
    context: *mut c_void,
) {
    let Some(context) = (unsafe { context.cast::<ObserverContext>().as_ref() }) else {
        return;
    };
    let pid = context.pid;
    let runtime = context.runtime.clone();
    let name = unsafe { notification.as_ref().to_string() };
    let window_id = unsafe { accessibility::window_id_of(element.as_ref()) }
        .ok()
        .flatten();
    let key = unsafe { CFHash(element.as_ptr().cast()) };
    if let Some(runtime) = runtime.upgrade() {
        runtime.borrow_mut().receive(pid, name, window_id, key);
    }
}

#[cfg(test)]
mod tests {
    use super::{is_observable_window, should_observe_application};
    use crate::accessibility::AXWindowFacts;

    #[test]
    fn window_observation_only_tracks_resizable_standard_windows() {
        let standard = AXWindowFacts {
            subrole: Some("AXStandardWindow".into()),
            has_titlebar: true,
            is_resizable: true,
            ..AXWindowFacts::default()
        };
        assert!(is_observable_window(&standard));
        assert!(!is_observable_window(&AXWindowFacts {
            is_resizable: false,
            ..standard.clone()
        }));
        assert!(!is_observable_window(&AXWindowFacts {
            has_titlebar: false,
            ..standard.clone()
        }));
        assert!(!is_observable_window(&AXWindowFacts {
            subrole: Some("AXDialog".into()),
            ..standard
        }));
    }

    #[test]
    fn window_observation_excludes_the_daemon_process_itself() {
        let own_pid = std::process::id() as i32;
        assert!(!should_observe_application(own_pid));
        assert!(!should_observe_application(0));
        assert!(should_observe_application(own_pid.saturating_add(1)));
    }
}
