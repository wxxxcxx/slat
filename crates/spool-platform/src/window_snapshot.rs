//! Background CG/AX window snapshot shared by desktop readers.

use crate::accessibility::{self, AXWindowFacts};
use crate::cg;
use spool_domain::{ProcessId, ReadError, Window, WindowId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const INITIAL_SNAPSHOT_WAIT: Duration = Duration::from_millis(750);

static SHARED: OnceLock<WindowSnapshotCache> = OnceLock::new();

thread_local! {
    static ACTIVE_RECONCILE_SNAPSHOT: RefCell<Option<Arc<WindowSnapshot>>> =
        const { RefCell::new(None) };
}

#[derive(Debug, Clone)]
pub(crate) struct FocusedWindowSnapshot {
    pub(crate) window_id: WindowId,
    pub(crate) pid: ProcessId,
    pub(crate) facts: AXWindowFacts,
}

#[derive(Debug)]
pub(crate) struct WindowSnapshot {
    #[allow(dead_code)]
    pub(crate) captured_at: Instant,
    pub(crate) request_id: u64,
    pub(crate) invalidation_epoch: u64,
    pub(crate) windows: Vec<Window>,
    pub(crate) windows_by_id: HashMap<WindowId, Window>,
    pub(crate) facts_by_window: HashMap<WindowId, AXWindowFacts>,
    pub(crate) errors_by_window: HashMap<WindowId, ReadError>,
    pub(crate) errors_by_pid: HashMap<ProcessId, ReadError>,
    pub(crate) hidden_by_pid: HashMap<ProcessId, bool>,
    pub(crate) focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
    pub(crate) capture_error: Option<ReadError>,
}

impl WindowSnapshot {
    fn failed(error: ReadError) -> Self {
        Self {
            captured_at: Instant::now(),
            request_id: 0,
            invalidation_epoch: 0,
            windows: Vec::new(),
            windows_by_id: HashMap::new(),
            facts_by_window: HashMap::new(),
            errors_by_window: HashMap::new(),
            errors_by_pid: HashMap::new(),
            hidden_by_pid: HashMap::new(),
            focused: Ok(None),
            capture_error: Some(error),
        }
    }

    fn as_result(self: &Arc<Self>) -> Result<Arc<Self>, ReadError> {
        if let Some(error) = self.capture_error.clone() {
            Err(error)
        } else {
            Ok(Arc::clone(self))
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RefreshRequest {
    id: u64,
    invalidation_epoch: u64,
}

#[derive(Debug, Default)]
struct SnapshotCacheState {
    snapshot: Option<Arc<WindowSnapshot>>,
    latest_invalidation: u64,
    next_request: u64,
    in_flight: Option<RefreshRequest>,
    completed_request: u64,
    completed_invalidation: u64,
    consumed_request: u64,
}

impl SnapshotCacheState {
    fn schedule_refresh(&mut self) {
        if self.in_flight.is_none() {
            self.next_request += 1;
            self.in_flight = Some(RefreshRequest {
                id: self.next_request,
                invalidation_epoch: self.latest_invalidation,
            });
        }
    }

    fn prepare(&mut self) -> Option<Arc<WindowSnapshot>> {
        let has_fresh_unconsumed = self.snapshot.is_some()
            && self.completed_request > self.consumed_request
            && self.completed_invalidation >= self.latest_invalidation;
        if has_fresh_unconsumed {
            return self.snapshot.clone();
        }
        self.schedule_refresh();
        None
    }

    fn invalidate(&mut self) {
        self.latest_invalidation += 1;
        self.schedule_refresh();
    }

    fn consume(&mut self) {
        self.consumed_request = self.completed_request;
    }

    fn valid_snapshot(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(ReadError::Unavailable(
                "AX window snapshot is warming".into(),
            ));
        };
        if self.completed_invalidation < self.latest_invalidation {
            return Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ));
        }
        Ok(Arc::clone(snapshot))
    }

    fn current(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        self.valid_snapshot()?.as_result()
    }

    fn next_refresh(&self) -> Option<RefreshRequest> {
        self.in_flight
    }

    fn publish(&mut self, request: RefreshRequest, mut snapshot: WindowSnapshot) -> bool {
        if request.invalidation_epoch < self.latest_invalidation {
            return false;
        }
        snapshot.request_id = request.id;
        snapshot.invalidation_epoch = request.invalidation_epoch;
        self.snapshot = Some(Arc::new(snapshot));
        self.completed_request = request.id;
        self.completed_invalidation = request.invalidation_epoch;
        self.in_flight = None;
        true
    }

    fn abandon_stale_refresh(&mut self) {
        self.in_flight = None;
        self.schedule_refresh();
    }
}

#[derive(Debug)]
struct SharedCache {
    state: Mutex<SnapshotCacheState>,
    ready: Condvar,
}

#[derive(Debug, Clone)]
pub(crate) struct WindowSnapshotCache {
    shared: Arc<SharedCache>,
}

impl WindowSnapshotCache {
    pub(crate) fn shared() -> Self {
        SHARED
            .get_or_init(|| {
                let cache = Self::start_worker();
                let _ = cache.prepare();
                cache
            })
            .clone()
    }

    pub(crate) fn invalidate_if_initialized() {
        if let Some(cache) = SHARED.get() {
            cache.invalidate();
        }
    }

    fn start_worker() -> Self {
        let cache = Self {
            shared: Arc::new(SharedCache {
                state: Mutex::new(SnapshotCacheState::default()),
                ready: Condvar::new(),
            }),
        };
        let worker_cache = cache.clone();
        thread::Builder::new()
            .name("spool-ax-window-snapshot".into())
            .spawn(move || worker_cache.run())
            .expect("AX window snapshot worker starts");
        cache
    }

    pub(crate) fn prepare(&self) -> bool {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prepared = state.prepare();
        drop(state);
        if let Some(snapshot) = prepared {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
            true
        } else {
            self.shared.ready.notify_one();
            false
        }
    }

    pub(crate) fn ensure_ready(&self) {
        let already_pinned = ACTIVE_RECONCILE_SNAPSHOT.with(|slot| slot.borrow().is_some());
        if already_pinned {
            return;
        }
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(snapshot) = state.valid_snapshot() {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
            return;
        }
        state.schedule_refresh();
        self.shared.ready.notify_one();
        let (state, _) = self
            .shared
            .ready
            .wait_timeout_while(state, INITIAL_SNAPSHOT_WAIT, |state| {
                state.snapshot.is_none() || state.completed_invalidation < state.latest_invalidation
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(snapshot) = state.valid_snapshot() {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
        }
    }

    pub(crate) fn commit(&self) {
        ACTIVE_RECONCILE_SNAPSHOT.with(|slot| {
            *slot.borrow_mut() = None;
        });
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.consume();
    }

    pub(crate) fn invalidate(&self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.invalidate();
        drop(state);
        self.shared.ready.notify_all();
    }

    pub(crate) fn current(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        if let Some(snapshot) = ACTIVE_RECONCILE_SNAPSHOT.with(|slot| slot.borrow().clone()) {
            return snapshot.as_result();
        }
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.current()
    }

    fn run(&self) {
        loop {
            let request = {
                let mut state = self
                    .shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                loop {
                    if let Some(request) = state.next_refresh() {
                        break request;
                    }
                    state = self
                        .shared
                        .ready
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            };

            let snapshot = capture().unwrap_or_else(WindowSnapshot::failed);
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.publish(request, snapshot) {
                drop(state);
                self.shared.ready.notify_all();
            } else {
                state.abandon_stale_refresh();
            }
        }
    }
}

fn capture() -> Result<WindowSnapshot, ReadError> {
    if !accessibility::accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let windows = cg::enumerate_all()?;
    let own_pid = ProcessId(std::process::id() as i32);
    let mut pids = windows
        .iter()
        .map(|window| window.pid)
        .filter(|pid| *pid != own_pid && pid.0 > 0)
        .collect::<HashSet<_>>();
    let mut facts_by_window = HashMap::new();
    let mut errors_by_window = HashMap::new();
    let mut errors_by_pid = HashMap::new();
    let mut hidden_by_pid = HashMap::new();

    for pid in pids.drain() {
        hidden_by_pid.insert(
            pid,
            super::appkit::app_is_hidden(pid.0)
                || accessibility::application_is_hidden(pid).unwrap_or(false),
        );
        let elements = match accessibility::window_elements(pid) {
            Ok(elements) => elements,
            Err(error) => {
                errors_by_pid.insert(pid, error);
                continue;
            }
        };
        for element in elements {
            let Ok(Some(window_id)) = accessibility::window_id_of(&element) else {
                continue;
            };
            match accessibility::read_facts(&element) {
                Ok(facts) => {
                    facts_by_window.insert(window_id, facts);
                }
                Err(error) => {
                    errors_by_window.insert(window_id, error);
                }
            }
        }
    }

    let focused = accessibility::focused_window().and_then(|focused| {
        focused
            .map(|(window_id, pid, element)| {
                accessibility::read_facts(&element).map(|facts| FocusedWindowSnapshot {
                    window_id,
                    pid,
                    facts,
                })
            })
            .transpose()
    });
    let windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();

    Ok(WindowSnapshot {
        captured_at: Instant::now(),
        request_id: 0,
        invalidation_epoch: 0,
        windows,
        windows_by_id,
        facts_by_window,
        errors_by_window,
        errors_by_pid,
        hidden_by_pid,
        focused,
        capture_error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{SnapshotCacheState, WindowSnapshot};
    use spool_domain::ReadError;

    fn snapshot() -> WindowSnapshot {
        WindowSnapshot {
            captured_at: std::time::Instant::now(),
            request_id: 0,
            invalidation_epoch: 0,
            windows: Vec::new(),
            windows_by_id: Default::default(),
            facts_by_window: Default::default(),
            errors_by_window: Default::default(),
            errors_by_pid: Default::default(),
            hidden_by_pid: Default::default(),
            focused: Ok(None),
            capture_error: None,
        }
    }

    #[test]
    fn prepare_consumes_one_generation_then_requests_the_next() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot()));
        let prepared = state.prepare().expect("fresh snapshot is ready");
        assert_eq!(prepared.request_id, request.id);
        assert_eq!(prepared.invalidation_epoch, 0);
        state.consume();
        assert!(state.prepare().is_none());
        assert_ne!(
            state.next_refresh().map(|request| request.id),
            Some(request.id)
        );
    }

    #[test]
    fn invalidation_rejects_the_published_snapshot_until_refresh() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot()));

        state.invalidate();
        assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
        let scheduled = state
            .next_refresh()
            .expect("invalidation immediately schedules a refresh");
        assert_eq!(scheduled.invalidation_epoch, 1);
        assert!(state.prepare().is_none());
        let refresh = state.next_refresh().expect("invalidation keeps refresh");
        assert_eq!(refresh.id, scheduled.id);
        assert!(state.publish(refresh, snapshot()));
        let current = state.current().expect("refreshed snapshot is readable");
        assert_eq!(current.request_id, refresh.id);
        assert_eq!(current.invalidation_epoch, 1);
    }

    #[test]
    fn invalidation_during_capture_discards_the_result_and_refreshes_again() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate();

        assert!(!state.publish(request, snapshot()));
        state.abandon_stale_refresh();
        let refresh = state.next_refresh().expect("new refresh is in flight");
        assert_eq!(refresh.invalidation_epoch, 1);
        assert!(state.publish(refresh, snapshot()));
        assert!(state.current().is_ok());
    }

    #[test]
    fn failed_capture_surfaces_once_then_retries_on_next_prepare() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            WindowSnapshot::failed(ReadError::Timeout("AXWindows".into()))
        ));

        assert!(matches!(state.current(), Err(ReadError::Timeout(_))));
        assert!(state.prepare().is_some());
        state.consume();
        assert!(state.prepare().is_none());
        let next = state.next_refresh().expect("next refresh scheduled");
        assert!(next.id > request.id);
    }

    #[test]
    fn prepare_pins_snapshot_across_mid_reconcile_invalidation_until_commit() {
        let cache = super::WindowSnapshotCache {
            shared: std::sync::Arc::new(super::SharedCache {
                state: std::sync::Mutex::new(SnapshotCacheState::default()),
                ready: std::sync::Condvar::new(),
            }),
        };
        assert!(!cache.prepare());
        let request = {
            let state = cache.shared.state.lock().expect("lock");
            state.next_refresh().expect("refresh scheduled")
        };
        assert!(
            cache
                .shared
                .state
                .lock()
                .expect("lock")
                .publish(request, snapshot())
        );

        assert!(cache.prepare());
        cache.invalidate();
        assert!(
            cache.current().is_ok(),
            "pinned snapshot remains valid for the current reconcile pass"
        );
        cache.commit();
        assert!(
            matches!(cache.current(), Err(ReadError::Unavailable(_))),
            "after commit, subsequent reads observe the invalidation"
        );
    }
}
