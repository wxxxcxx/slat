use super::ax::{
    add_notification, ax_changed, element_key, is_observable_window, observation_scope,
};
use super::shared::{ObserverCommand, ObserverShared, WorkerLoopHandle, drain_observer_events};
use crate::accessibility;
use crate::window_snapshot::WindowSnapshotCache;
use objc2_application_services::{AXError, AXObserver};
use objc2_core_foundation::{
    CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext, kCFRunLoopCommonModes,
};
use slat_platform_api::legacy::{ProcessId, WindowFactChange, WindowId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub(super) const WINDOW_CREATED: &str = "AXWindowCreated";
pub(super) const WINDOW_MOVED: &str = "AXWindowMoved";
pub(super) const WINDOW_RESIZED: &str = "AXWindowResized";
pub(super) const WINDOW_MINIATURIZED: &str = "AXWindowMiniaturized";
pub(super) const WINDOW_DEMINIATURIZED: &str = "AXWindowDeminiaturized";
pub(super) const WINDOW_DESTROYED: &str = "AXUIElementDestroyed";
pub(super) const FOCUSED_WINDOW_CHANGED: &str = "AXFocusedWindowChanged";

pub(super) struct ObserverContext {
    pub(super) pid: ProcessId,
    pub(super) worker: Weak<RefCell<ObserverWorker>>,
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
        if let Some(run_loop) = CFRunLoop::current() {
            run_loop.remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        }
    }
}

pub(super) struct ObserverWorker {
    self_weak: Weak<RefCell<ObserverWorker>>,
    shared: Arc<ObserverShared>,
    run_loop: CFRetained<CFRunLoop>,
    wakeup_source: Option<CFRetained<CFRunLoopSource>>,
    observations: BTreeMap<ProcessId, ApplicationObservation>,
}

impl ObserverWorker {
    fn emit(&self, change: WindowFactChange) {
        WindowSnapshotCache::invalidate_if_initialized(observation_scope(change));
        if self.shared.event_tx.send(change).is_ok() {
            let observer_id = self.shared.observer_id;
            crate::dispatch_async_to_main(move || drain_observer_events(observer_id));
        }
    }

    fn refresh_focused_fact(&self) {
        WindowSnapshotCache::refresh_focused_if_initialized();
    }

    fn record_failure(&self, pid: ProcessId, reason: String) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.failed_pids.insert(pid);
        state.pending_failures.push((pid, reason));
    }

    fn observe_one(&mut self, pid: ProcessId, emit_existing: bool) -> Result<(), String> {
        if self.observations.contains_key(&pid) {
            return Ok(());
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
        self.run_loop
            .add_source(Some(&source), unsafe { kCFRunLoopCommonModes });

        let context = Box::new(ObserverContext {
            pid,
            worker: self.self_weak.clone(),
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
        // Focus tracking is an enhancement: some applications do not expose
        // `AXFocusedWindowChanged`, and losing window observation because of it
        // would be worse than losing the fast focus path.
        let _ = add_notification(
            &observation._observer,
            &application,
            FOCUSED_WINDOW_CHANGED,
            observation.context_pointer,
        );
        self.observations.insert(pid, observation);
        let appeared = self.register_windows(pid)?;
        if emit_existing {
            // AX never replays `AXWindowCreated` for a window that existed
            // before the observer attached. A launch notification can arrive
            // after the application's first window, so report what the
            // enumeration found instead of waiting for the one-second poll.
            for window_id in appeared {
                self.emit(WindowFactChange::Appeared(window_id));
            }
        }
        Ok(())
    }

    fn register_windows(&mut self, pid: ProcessId) -> Result<Vec<WindowId>, String> {
        let Some(mut observation) = self.observations.remove(&pid) else {
            return Err(format!("application {pid:?} is not observed"));
        };
        let result = register_windows_in(&mut observation);
        self.observations.insert(pid, observation);
        result
    }

    pub(super) fn receive(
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
                    self.record_failure(pid, reason);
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
            FOCUSED_WINDOW_CHANGED => {
                // The cached focus fact is a fast path for the snapshot; the
                // daemon also needs the event so it can play a focus ring
                // (ticket 03). Both are best effort: an application that
                // never publishes the notification simply produces neither.
                self.refresh_focused_fact();
                self.shared.notify_focus_change();
            }
            _ => {}
        }
    }

    fn process_commands(&mut self) {
        let (current_generation, commands) = {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let commands = state.commands.drain(..).collect::<Vec<_>>();
            (state.generation, commands)
        };

        for command in commands {
            match command {
                ObserverCommand::Observe {
                    generation,
                    pids,
                    emit_existing,
                } => {
                    if generation != current_generation {
                        continue;
                    }
                    for pid in pids {
                        if self.observations.contains_key(&pid) {
                            continue;
                        }
                        if let Err(reason) = self.observe_one(pid, emit_existing) {
                            // Drop the half-built observation so a later
                            // launch/activation retry can create it again.
                            self.observations.remove(&pid);
                            self.record_failure(pid, reason);
                        }
                    }
                }
                ObserverCommand::Reregister { generation, pids } => {
                    if generation != current_generation {
                        continue;
                    }
                    for pid in pids {
                        if !self.observations.contains_key(&pid) {
                            continue;
                        }
                        // A background refresh is retried by the next Space
                        // change; recording it as a failure would drop the
                        // application's observation entirely.
                        if let Ok(appeared) = self.register_windows(pid) {
                            for window_id in appeared {
                                self.emit(WindowFactChange::Appeared(window_id));
                            }
                        }
                    }
                }
                ObserverCommand::Remove { generation, pid } => {
                    if generation != current_generation {
                        continue;
                    }
                    self.observations.remove(&pid);
                }
                ObserverCommand::Stop { generation } => {
                    if generation != current_generation {
                        continue;
                    }
                    self.observations.clear();
                }
                ObserverCommand::Shutdown => {
                    self.observations.clear();
                    if let Some(source) = self.wakeup_source.take() {
                        source.invalidate();
                    }
                    self.run_loop.stop();
                }
            }
        }
    }
}

fn register_windows_in(observation: &mut ApplicationObservation) -> Result<Vec<WindowId>, String> {
    let elements = accessibility::window_elements(observation.context.pid)
        .map_err(|error| error.to_string())?;
    // Re-registration after a Space change sees the windows already observed as
    // well as the ones that just became enumerable. Only the latter need a new
    // notification; adding an existing one again would be a duplicate.
    let candidates = unregistered_candidates(
        &observation.windows,
        elements
            .into_iter()
            .map(|element| (element_key(&element), element)),
    );
    let mut appeared = Vec::new();
    for (key, element) in candidates {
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
        observation.windows.insert(key, window_id);
        appeared.push(window_id);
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

/// The elements whose notifications the observation does not hold yet.
///
/// Identity is the accessibility element's hash, which is also what the destroy
/// callback maps back to a window; an element the observation already tracks
/// keeps its registration and must not be added again.
pub(super) fn unregistered_candidates<T>(
    known: &BTreeMap<usize, WindowId>,
    candidates: impl IntoIterator<Item = (usize, T)>,
) -> Vec<(usize, T)> {
    candidates
        .into_iter()
        .filter(|(key, _)| !known.contains_key(key))
        .collect()
}

struct WorkerPerformInfo {
    worker: Rc<RefCell<ObserverWorker>>,
}

unsafe extern "C-unwind" fn perform_wakeup(info: *mut c_void) {
    let Some(perform) = (unsafe { info.cast::<WorkerPerformInfo>().as_ref() }) else {
        return;
    };
    perform.worker.borrow_mut().process_commands();
}

pub(super) fn run_observer_worker(shared: Arc<ObserverShared>) {
    let run_loop = CFRunLoop::current().expect("worker thread has a CFRunLoop");
    let worker = Rc::new(RefCell::new(ObserverWorker {
        self_weak: Weak::new(),
        shared: Arc::clone(&shared),
        run_loop: run_loop.clone(),
        wakeup_source: None,
        observations: BTreeMap::new(),
    }));
    worker.borrow_mut().self_weak = Rc::downgrade(&worker);

    let perform_ptr = Box::into_raw(Box::new(WorkerPerformInfo {
        worker: Rc::clone(&worker),
    }));
    let mut context = CFRunLoopSourceContext {
        version: 0,
        info: perform_ptr.cast(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(perform_wakeup),
    };
    let wakeup_source = unsafe { CFRunLoopSource::new(None, 0, &mut context) }
        .expect("observer CFRunLoopSource created");
    run_loop.add_source(Some(&wakeup_source), unsafe { kCFRunLoopCommonModes });
    worker.borrow_mut().wakeup_source = Some(wakeup_source.clone());

    {
        let mut state = shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.loop_handle = Some(WorkerLoopHandle {
            run_loop: run_loop.clone(),
            wakeup_source: wakeup_source.clone(),
        });
        shared.ready.notify_all();
    }

    worker.borrow_mut().process_commands();
    while !shared.is_shutdown() {
        CFRunLoop::run();
    }

    worker.borrow_mut().observations.clear();
    if let Some(source) = worker.borrow_mut().wakeup_source.take() {
        source.invalidate();
    }
    {
        let mut state = shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.loop_handle = None;
    }
    unsafe {
        drop(Box::from_raw(perform_ptr));
    }
}
