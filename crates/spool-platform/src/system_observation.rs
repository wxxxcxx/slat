//! AppKit/ApplicationServices push observation adapters.

use crate::accessibility;
use crate::window_snapshot::WindowSnapshotCache;
use objc2::msg_send;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{
    CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext, CFString, kCFRunLoopCommonModes,
};
use objc2_foundation::NSArray;
use spool_domain::{
    ProcessId, ReadError, WindowFactChange, WindowId, WindowObservationFailure, WindowObserving,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

const WINDOW_CREATED: &str = "AXWindowCreated";
const WINDOW_MOVED: &str = "AXWindowMoved";
const WINDOW_RESIZED: &str = "AXWindowResized";
const WINDOW_MINIATURIZED: &str = "AXWindowMiniaturized";
const WINDOW_DEMINIATURIZED: &str = "AXWindowDeminiaturized";
const WINDOW_DESTROYED: &str = "AXUIElementDestroyed";
const FOCUSED_WINDOW_CHANGED: &str = "AXFocusedWindowChanged";

/// Upper bound on applications the daemon observes *in anticipation* of a
/// window: everything running at startup plus applications reported by launch
/// and activation events.
///
/// Applications that already own a managed window bypass this budget because
/// dropping their observation would lose the facts the engine renders. The
/// bound only limits speculative coverage; past it, a new application keeps
/// working through the one-second Session Window Set poll.
pub(crate) const MAX_PROACTIVE_APPLICATIONS: usize = 64;

/// The part of AppKit's activation policy that decides observation scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApplicationRole {
    /// A foreground application with a Dock entry and a menu bar.
    Regular,
    /// A menu-bar-only application that can still own real windows.
    Accessory,
    /// A background agent or XPC service; AX observers for these mostly fail
    /// and their transient windows are not user layout targets.
    Prohibited,
}

impl ApplicationRole {
    fn from_policy(policy: NSApplicationActivationPolicy) -> Self {
        if policy == NSApplicationActivationPolicy::Regular {
            Self::Regular
        } else if policy == NSApplicationActivationPolicy::Accessory {
            Self::Accessory
        } else {
            Self::Prohibited
        }
    }

    /// The startup sweep only covers Dock applications.
    ///
    /// Reading `AXWindows` for every accessory and background process at
    /// startup is the expensive part -- an unresponsive helper costs the full
    /// messaging timeout -- and the one-second poll still covers their windows.
    const fn observed_at_startup(self) -> bool {
        matches!(self, Self::Regular)
    }

    /// A launch or activation event is the moment a user-facing window can
    /// appear, including from a menu-bar application, so only background-only
    /// processes stay out of scope.
    const fn observed_on_event(self) -> bool {
        !matches!(self, Self::Prohibited)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObservationTrigger {
    Startup,
    LaunchOrActivation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProactiveAdmission {
    Observe,
    AlreadyTracked,
    OutOfScope,
    LimitReached,
}

/// Decide whether one application may be observed before it owns a window.
///
/// Kept as a pure function so the scope and budget rules are deterministic and
/// testable without starting the AX worker.
fn admit_proactive(
    trigger: ObservationTrigger,
    role: ApplicationRole,
    already_tracked: bool,
    observed: usize,
    limit: usize,
) -> ProactiveAdmission {
    if already_tracked {
        return ProactiveAdmission::AlreadyTracked;
    }
    let in_scope = match trigger {
        ObservationTrigger::Startup => role.observed_at_startup(),
        ObservationTrigger::LaunchOrActivation => role.observed_on_event(),
    };
    if !in_scope {
        return ProactiveAdmission::OutOfScope;
    }
    if observed >= limit {
        return ProactiveAdmission::LimitReached;
    }
    ProactiveAdmission::Observe
}

static NEXT_OBSERVER_ID: AtomicU64 = AtomicU64::new(1);

type OnChangeCallback = Rc<RefCell<Option<Box<dyn FnMut(WindowFactChange)>>>>;

struct ObserverFrontend {
    receiver: Receiver<WindowFactChange>,
    on_change: OnChangeCallback,
}

thread_local! {
    static FRONTENDS: RefCell<HashMap<u64, ObserverFrontend>> = RefCell::new(HashMap::new());
}

unsafe extern "C" {
    fn CFHash(value: *const c_void) -> usize;
}

fn drain_observer_events(observer_id: u64) {
    let entry = FRONTENDS.with(|frontends| {
        let frontends = frontends.borrow();
        let frontend = frontends.get(&observer_id)?;
        let changes: Vec<_> = frontend.receiver.try_iter().collect();
        if changes.is_empty() {
            return None;
        }
        Some((changes, Rc::clone(&frontend.on_change)))
    });
    let Some((changes, on_change)) = entry else {
        return;
    };
    let mut callback = on_change.borrow_mut();
    if let Some(callback) = callback.as_mut() {
        for change in changes {
            callback(change);
        }
    }
}

struct WorkerLoopHandle {
    run_loop: CFRetained<CFRunLoop>,
    wakeup_source: CFRetained<CFRunLoopSource>,
}

// `CFRunLoopWakeUp`, `CFRunLoopStop`, and `CFRunLoopSourceSignal` are thread-safe
// CoreFoundation operations used only to signal the dedicated observer run loop.
unsafe impl Send for WorkerLoopHandle {}
unsafe impl Sync for WorkerLoopHandle {}

#[derive(Debug)]
enum ObserverCommand {
    Observe {
        generation: u64,
        pids: Vec<ProcessId>,
        /// Report windows that already exist when the observer attaches as
        /// `Appeared`. Only launch/activation registrations want that: a
        /// window can be created before the launch notification is delivered,
        /// and no `AXWindowCreated` will ever arrive for it.
        emit_existing: bool,
    },
    /// Re-enumerate the windows of applications already observed.
    ///
    /// `AXWindows` only lists the active Space's windows, so an application
    /// first observed while its windows were elsewhere has no window
    /// notifications. A Space change makes those windows enumerable.
    Reregister {
        generation: u64,
        pids: Vec<ProcessId>,
    },
    Remove {
        generation: u64,
        pid: ProcessId,
    },
    Stop {
        generation: u64,
    },
    Shutdown,
}

#[derive(Default)]
struct ObserverCommandState {
    generation: u64,
    commands: VecDeque<ObserverCommand>,
    pending_failures: Vec<(ProcessId, String)>,
    failed_pids: BTreeSet<ProcessId>,
    shutdown: bool,
    loop_handle: Option<WorkerLoopHandle>,
}

/// Queue a re-registration, merging a pending one for the same generation.
///
/// Merging rather than appending keeps the queue from growing with every Space
/// event the user triggers; the worker still re-enumerates each PID once.
fn enqueue_reregister(state: &mut ObserverCommandState, generation: u64, pids: Vec<ProcessId>) {
    if pids.is_empty() {
        return;
    }
    for command in &mut state.commands {
        let ObserverCommand::Reregister {
            generation: queued_generation,
            pids: queued_pids,
        } = command
        else {
            continue;
        };
        if *queued_generation != generation {
            continue;
        }
        for pid in pids {
            if !queued_pids.contains(&pid) {
                queued_pids.push(pid);
            }
        }
        return;
    }
    state
        .commands
        .push_back(ObserverCommand::Reregister { generation, pids });
}

struct ObserverShared {
    state: Mutex<ObserverCommandState>,
    ready: Condvar,
    event_tx: Sender<WindowFactChange>,
    observer_id: u64,
}

impl ObserverShared {
    fn signal_worker(&self) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(handle) = state.loop_handle.as_ref() {
            handle.wakeup_source.signal();
            handle.run_loop.wake_up();
        }
    }

    fn enqueue(&self, command: ObserverCommand) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.commands.push_back(command);
        if let Some(handle) = state.loop_handle.as_ref() {
            handle.wakeup_source.signal();
            handle.run_loop.wake_up();
        }
    }

    /// Queue one re-registration for the applications already observed.
    ///
    /// Repeated Space events coalesce into one pending command, because a
    /// second re-registration cannot discover anything the first one missed and
    /// each one costs an `AXWindows` round trip per application.
    fn enqueue_reregister(&self, generation: u64, pids: Vec<ProcessId>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        enqueue_reregister(&mut state, generation, pids);
        if let Some(handle) = state.loop_handle.as_ref() {
            handle.wakeup_source.signal();
            handle.run_loop.wake_up();
        }
    }

    fn is_shutdown(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shutdown
    }
}

struct ObserverContext {
    pid: ProcessId,
    worker: Weak<RefCell<ObserverWorker>>,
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

struct ObserverWorker {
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
            FOCUSED_WINDOW_CHANGED => self.refresh_focused_fact(),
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
fn unregistered_candidates<T>(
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

fn run_observer_worker(shared: Arc<ObserverShared>) {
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

/// Production observer for the six window-level facts Spool renders.
pub struct SystemWindowObserver {
    observer_id: u64,
    shared: Arc<ObserverShared>,
    tracked_pids: BTreeSet<ProcessId>,
    reported_failures: BTreeSet<ProcessId>,
    generation: u64,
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
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("spool-ax-observer".into())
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

/// What one AX notification can contradict in the published snapshot.
///
/// A move, resize, minimize or restore changes one window's facts. A window
/// that appeared or vanished changes the window list itself, which is only a
/// fact once the whole inventory has been read again (ADR-0032).
fn observation_scope(change: WindowFactChange) -> crate::window_snapshot::InvalidationScope {
    use crate::window_snapshot::InvalidationScope as Scope;
    match change {
        WindowFactChange::Appeared(_) | WindowFactChange::Vanished(_) => Scope::Inventory,
        WindowFactChange::Moved(window_id)
        | WindowFactChange::Resized(window_id)
        | WindowFactChange::Minimized(window_id)
        | WindowFactChange::Restored(window_id) => Scope::Window(window_id),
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
    let worker = context.worker.clone();
    let name = unsafe { notification.as_ref().to_string() };
    let window_id = unsafe { accessibility::window_id_of(element.as_ref()) }
        .ok()
        .flatten();
    let key = unsafe { CFHash(element.as_ptr().cast()) };
    if let Some(worker) = worker.upgrade() {
        worker.borrow_mut().receive(pid, name, window_id, key);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ObserverCommand, ObserverCommandState, SystemWindowObserver, drain_observer_events,
        enqueue_reregister, is_observable_window, should_observe_application,
        unregistered_candidates,
    };
    use crate::accessibility::AXWindowFacts;
    use spool_domain::{ProcessId, WindowFactChange, WindowId, WindowObserving};
    use std::cell::RefCell;
    use std::rc::Rc;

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

    #[test]
    fn queued_window_fact_changes_drain_to_main_callback_and_stop_clears_tracked_apps() {
        let mut observer = SystemWindowObserver::new();
        let received = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&received);
        observer.set_on_change(Some(Box::new(move |change| {
            sink.borrow_mut().push(change);
        })));

        observer
            .shared
            .event_tx
            .send(WindowFactChange::Moved(WindowId(77)))
            .expect("send queued fact");
        drain_observer_events(observer.observer_id);
        assert_eq!(
            *received.borrow(),
            vec![WindowFactChange::Moved(WindowId(77))]
        );

        observer.tracked_pids.insert(ProcessId(42));
        assert_eq!(observer.observed_application_count(), 1);
        let queued_before = observer.shared.state.lock().expect("lock").commands.len();
        let _ = observer.observe_applications(&[ProcessId(42)]);
        let queued_after = observer.shared.state.lock().expect("lock").commands.len();
        assert_eq!(queued_before, queued_after);

        observer.stop();
        assert_eq!(observer.observed_application_count(), 0);
        assert_eq!(observer.generation, 1);
        observer
            .shared
            .enqueue(ObserverCommand::Stop { generation: 1 });
    }

    /// Re-registration must add notifications only for windows the observation
    /// does not know yet: repeat Space events cannot duplicate registrations.
    #[test]
    fn reregistration_skips_windows_that_are_already_observed() {
        let known = std::collections::BTreeMap::from([(11, WindowId(101)), (22, WindowId(102))]);
        assert_eq!(
            unregistered_candidates(&known, [(11, WindowId(101)), (33, WindowId(103))]),
            vec![(33, WindowId(103))],
            "only the window the observation does not track may be registered again"
        );
        assert!(
            unregistered_candidates(&known, [(11, WindowId(101))]).is_empty(),
            "an unchanged application produces no duplicate registration"
        );
    }

    #[test]
    fn repeated_space_changes_coalesce_into_one_reregistration() {
        let mut state = ObserverCommandState::default();
        enqueue_reregister(&mut state, 0, vec![ProcessId(42)]);
        enqueue_reregister(&mut state, 0, vec![ProcessId(42), ProcessId(43)]);

        assert_eq!(
            state.commands.len(),
            1,
            "a second Space event must not queue a second re-registration"
        );
        match &state.commands[0] {
            ObserverCommand::Reregister { pids, .. } => assert_eq!(
                pids,
                &vec![ProcessId(42), ProcessId(43)],
                "applications tracked between the two events are still re-enumerated"
            ),
            other => panic!("expected a re-registration, got {other:?}"),
        }

        enqueue_reregister(&mut state, 1, vec![ProcessId(42)]);
        assert_eq!(
            state.commands.len(),
            2,
            "a new observer generation is a different command"
        );
    }

    #[test]
    fn reregistration_without_tracked_applications_queues_nothing() {
        let mut state = ObserverCommandState::default();
        enqueue_reregister(&mut state, 0, Vec::new());
        assert!(state.commands.is_empty());
    }
}

#[cfg(test)]
mod proactive_scope_tests {
    use super::{
        ApplicationRole, MAX_PROACTIVE_APPLICATIONS, ObservationTrigger, ProactiveAdmission,
        SystemWindowObserver, admit_proactive,
    };
    use spool_domain::{ProcessId, WindowObserving};

    #[test]
    fn startup_scope_covers_foreground_applications_only() {
        for (role, expected) in [
            (ApplicationRole::Regular, ProactiveAdmission::Observe),
            (ApplicationRole::Accessory, ProactiveAdmission::OutOfScope),
            (ApplicationRole::Prohibited, ProactiveAdmission::OutOfScope),
        ] {
            assert_eq!(
                admit_proactive(ObservationTrigger::Startup, role, false, 0, 64),
                expected,
                "startup role {role:?}"
            );
        }
    }

    #[test]
    fn launch_and_activation_cover_menu_bar_apps_but_not_background_services() {
        for (role, expected) in [
            (ApplicationRole::Regular, ProactiveAdmission::Observe),
            (ApplicationRole::Accessory, ProactiveAdmission::Observe),
            (ApplicationRole::Prohibited, ProactiveAdmission::OutOfScope),
        ] {
            assert_eq!(
                admit_proactive(ObservationTrigger::LaunchOrActivation, role, false, 0, 64),
                expected,
                "event role {role:?}"
            );
        }
    }

    #[test]
    fn proactive_observation_is_capped_and_tracked_apps_do_not_consume_budget() {
        let limit = MAX_PROACTIVE_APPLICATIONS;
        assert_eq!(
            admit_proactive(
                ObservationTrigger::Startup,
                ApplicationRole::Regular,
                false,
                limit - 1,
                limit
            ),
            ProactiveAdmission::Observe
        );
        assert_eq!(
            admit_proactive(
                ObservationTrigger::Startup,
                ApplicationRole::Regular,
                false,
                limit,
                limit
            ),
            ProactiveAdmission::LimitReached
        );
        assert_eq!(
            admit_proactive(
                ObservationTrigger::Startup,
                ApplicationRole::Regular,
                true,
                limit,
                limit
            ),
            ProactiveAdmission::AlreadyTracked,
            "re-observing a tracked application must not hit the cap"
        );
        assert_eq!(
            admit_proactive(
                ObservationTrigger::Startup,
                ApplicationRole::Accessory,
                false,
                limit,
                limit
            ),
            ProactiveAdmission::OutOfScope,
            "an out-of-scope application must not be reported as capped"
        );
    }

    #[test]
    fn an_application_past_the_cap_is_diagnosed_and_not_queued() {
        let mut observer = SystemWindowObserver::new();
        observer.tracked_pids = (1..=MAX_PROACTIVE_APPLICATIONS as i32)
            .map(ProcessId)
            .collect();

        let failures = observer.observe_application_event(ProcessId(9000));

        assert_eq!(
            observer.observed_application_count(),
            MAX_PROACTIVE_APPLICATIONS,
            "the proactive budget must not grow past its cap"
        );
        assert!(
            failures
                .iter()
                .any(|failure| failure.pid == ProcessId(9000) && failure.reason.contains("capped")),
            "the refused application must surface the polling fallback: {failures:?}"
        );
        let queued = observer
            .shared
            .state
            .lock()
            .expect("observer state")
            .commands
            .iter()
            .any(|command| {
                matches!(
                    command,
                    super::ObserverCommand::Observe { pids, .. } if pids.contains(&ProcessId(9000))
                )
            });
        assert!(!queued, "a capped application must not enter the AX queue");
    }
}
