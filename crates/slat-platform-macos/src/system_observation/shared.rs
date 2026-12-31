use objc2_core_foundation::{CFRetained, CFRunLoop, CFRunLoopSource};
use slat_platform_api::legacy::{ProcessId, WindowFactChange};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Condvar, Mutex};

pub(super) static NEXT_OBSERVER_ID: AtomicU64 = AtomicU64::new(1);

pub(super) type OnChangeCallback = Rc<RefCell<Option<Box<dyn FnMut(WindowFactChange)>>>>;

pub(super) struct ObserverFrontend {
    pub(super) receiver: Receiver<WindowFactChange>,
    pub(super) on_change: OnChangeCallback,
}

thread_local! {
    pub(super) static FRONTENDS: RefCell<HashMap<u64, ObserverFrontend>> = RefCell::new(HashMap::new());
}

pub(super) fn drain_observer_events(observer_id: u64) {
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

pub(super) struct WorkerLoopHandle {
    pub(super) run_loop: CFRetained<CFRunLoop>,
    pub(super) wakeup_source: CFRetained<CFRunLoopSource>,
}

// `CFRunLoopWakeUp`, `CFRunLoopStop`, and `CFRunLoopSourceSignal` are thread-safe
// CoreFoundation operations used only to signal the dedicated observer run loop.
unsafe impl Send for WorkerLoopHandle {}
unsafe impl Sync for WorkerLoopHandle {}

#[derive(Debug)]
pub(super) enum ObserverCommand {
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
pub(super) struct ObserverCommandState {
    pub(super) generation: u64,
    pub(super) commands: VecDeque<ObserverCommand>,
    pub(super) pending_failures: Vec<(ProcessId, String)>,
    pub(super) failed_pids: BTreeSet<ProcessId>,
    pub(super) shutdown: bool,
    pub(super) loop_handle: Option<WorkerLoopHandle>,
}

/// Queue a re-registration, merging a pending one for the same generation.
///
/// Merging rather than appending keeps the queue from growing with every Space
/// event the user triggers; the worker still re-enumerates each PID once.
pub(super) fn enqueue_reregister(
    state: &mut ObserverCommandState,
    generation: u64,
    pids: Vec<ProcessId>,
) {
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

pub(super) struct ObserverShared {
    pub(super) state: Mutex<ObserverCommandState>,
    pub(super) ready: Condvar,
    pub(super) event_tx: Sender<WindowFactChange>,
    pub(super) observer_id: u64,
    /// The daemon's focus-change ping. Called on the observer worker's thread
    /// for every `AXFocusedWindowChanged` an observed application reports, and
    /// it must only enqueue main-thread work (see the port's `Send` bound).
    pub(super) focus_change: Mutex<Option<Box<dyn FnMut() + Send>>>,
}

impl ObserverShared {
    /// Report one Accessibility focus change to the daemon's ping. A poisoned
    /// or absent callback is a no-op: losing a focus notification must never
    /// take the window observation down with it.
    pub(super) fn notify_focus_change(&self) {
        let mut focus_change = self
            .focus_change
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(callback) = focus_change.as_mut() {
            callback();
        }
    }

    pub(super) fn signal_worker(&self) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(handle) = state.loop_handle.as_ref() {
            handle.wakeup_source.signal();
            handle.run_loop.wake_up();
        }
    }

    pub(super) fn enqueue(&self, command: ObserverCommand) {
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
    pub(super) fn enqueue_reregister(&self, generation: u64, pids: Vec<ProcessId>) {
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

    pub(super) fn is_shutdown(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shutdown
    }
}
