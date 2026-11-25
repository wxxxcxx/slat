//! Background CG/AX window snapshot shared by desktop readers.

use crate::accessibility::{self, AXWindowFacts};
use crate::cg;
use spool_domain::{LiveWindow, ProcessId, ReadError, RecentWindowSnapshot, Window, WindowId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const INITIAL_SNAPSHOT_WAIT: Duration = Duration::from_millis(750);

/// Shortest extent that still describes a real application window.
///
/// The WindowServer inventory also carries per-application helper windows
/// (a 1920×30 strip is common) and shadow records. Counting those as evidence
/// of a real window would make every accessory application look unenumerated.
const MIN_REAL_WINDOW_EXTENT: f64 = 50.0;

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

/// One application `AXWindows` did not enumerate even though it owns windows.
///
/// Accessibility filters `AXWindows` to the windows WindowServer reports
/// on-screen on the *active* Space. An application whose windows are all on
/// another Space (or minimized) answers with an empty array and no error, so an
/// empty read is "not enumerated this generation", never "owns no window".
/// Keeping that apart from `errors_by_pid` preserves ADR-0032's rule that a
/// missing fact is not a failed read: the windows keep their degraded
/// `LiveWindow` shape instead of failing the whole batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowEnumerationGap {
    pub(crate) pid: ProcessId,
    /// Real windows the WindowServer still reports for this application.
    pub(crate) real_windows: usize,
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
    /// Applications `AXWindows` returned empty for while the WindowServer
    /// inventory still lists a real window. Sorted by PID.
    pub(crate) enumeration_gaps: Vec<WindowEnumerationGap>,
    pub(crate) hidden_by_pid: HashMap<ProcessId, bool>,
    pub(crate) focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
    pub(crate) capture_error: Option<ReadError>,
}

#[derive(Debug, Clone)]
pub(crate) struct RecentFocusedWindow {
    pub(crate) window: Window,
    pub(crate) facts: AXWindowFacts,
    pub(crate) hidden: bool,
}

impl WindowSnapshot {
    /// The error recorded for one window, preferring a whole-PID failure when
    /// the application element itself was unreadable.
    pub(crate) fn error_for_window(
        &self,
        window_id: WindowId,
        pid: ProcessId,
    ) -> Option<&ReadError> {
        self.errors_by_pid
            .get(&pid)
            .or_else(|| self.errors_by_window.get(&window_id))
    }

    /// Whether one window's Accessibility tree was closed to this process.
    ///
    /// A denial recorded per PID or per window is *not* a statement about the
    /// caller's own permission: `capture` gates the whole generation on
    /// `AXIsProcessTrusted` and records that failure in `capture_error`
    /// instead. Callers must treat these windows as unreadable, not as a
    /// reason to fail an otherwise usable inventory.
    pub(crate) fn window_is_accessibility_denied(
        &self,
        window_id: WindowId,
        pid: ProcessId,
    ) -> bool {
        matches!(
            self.error_for_window(window_id, pid),
            Some(ReadError::AccessibilityDenied)
        )
    }

    /// How many PIDs refused Accessibility despite this process holding it.
    ///
    /// Denials are recorded once per PID in `errors_by_pid`, never once per
    /// window, so diagnostics can report an aggregate instead of one error for
    /// every window of an unreadable application.
    pub(crate) fn denied_pid_count(&self) -> usize {
        self.errors_by_pid
            .values()
            .filter(|error| matches!(error, ReadError::AccessibilityDenied))
            .count()
    }

    /// Whether any window in this generation is unreadable because its
    /// application refused Accessibility. One aggregate scan lets callers skip
    /// the per-window lookup entirely for the common, fully readable case.
    pub(crate) fn has_accessibility_denials(&self) -> bool {
        self.denied_pid_count() > 0
            || self
                .errors_by_window
                .values()
                .any(|error| matches!(error, ReadError::AccessibilityDenied))
    }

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
            enumeration_gaps: Vec::new(),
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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecentWindowFact {
    pub(crate) frame: Option<spool_domain::Rect>,
    pub(crate) is_full_screen: bool,
    pub(crate) snapshot: RecentWindowSnapshot,
}

#[derive(Debug, Default)]
struct SnapshotCacheState {
    snapshot: Option<Arc<WindowSnapshot>>,
    recent_window_facts: HashMap<WindowId, RecentWindowFact>,
    recent_focused: Option<RecentFocusedWindow>,
    /// Sequence of the newest focus read whose result was adopted. Sequences
    /// are handed out when a read *starts*, so a slower, older read cannot
    /// overwrite a newer answer that already landed.
    adopted_focus_read_seq: u64,
    next_focus_read_seq: u64,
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

    fn recent_window_fact(&self, window_id: WindowId) -> Option<RecentWindowFact> {
        self.recent_window_facts.get(&window_id).cloned()
    }

    fn recent_focused_window(&self) -> Option<RecentFocusedWindow> {
        self.recent_focused.clone()
    }

    /// Reserve the ordering sequence for one focus read.
    ///
    /// Call this *before* the AX read. Only the moment a read starts orders it
    /// against another reader; a sequence taken while writing the result back
    /// would order the writes, not the facts they carry.
    fn reserve_focus_read_seq(&mut self) -> u64 {
        self.next_focus_read_seq += 1;
        self.next_focus_read_seq
    }

    /// Adopt one focus read unless the retained fact already came from a read
    /// that started later. A rejected result is dropped rather than queued:
    /// the retained fact stays as the newer read left it, and the next read
    /// reports the focus that is current by then.
    fn replace_recent_focused(&mut self, focused: Option<RecentFocusedWindow>, seq: u64) {
        if seq < self.adopted_focus_read_seq {
            return;
        }
        self.adopted_focus_read_seq = seq;
        self.recent_focused = focused;
    }

    fn replace_focused(
        &mut self,
        focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
        seq: u64,
    ) {
        match focused {
            Ok(Some(focused)) => self.replace_recent_focused(
                Some(RecentFocusedWindow {
                    window: Window {
                        id: focused.window_id,
                        pid: focused.pid,
                        app_name: None,
                        layer: spool_domain::WindowLayer::Normal,
                        is_on_screen: true,
                        snapshot: None,
                        cg_bounds: None,
                    },
                    facts: focused.facts,
                    hidden: false,
                }),
                seq,
            ),
            Ok(None) => self.replace_recent_focused(None, seq),
            // A failed read is a missing fact, not an empty one: keep the
            // retained fact and let the next read report the focus.
            Err(_) => {}
        }
    }

    fn publish(&mut self, request: RefreshRequest, mut snapshot: WindowSnapshot) -> bool {
        if request.invalidation_epoch < self.latest_invalidation {
            return false;
        }
        snapshot.request_id = request.id;
        snapshot.invalidation_epoch = request.invalidation_epoch;
        for window in &snapshot.windows {
            let Some(facts) = snapshot.facts_by_window.get(&window.id) else {
                continue;
            };
            let hidden = snapshot
                .hidden_by_pid
                .get(&window.pid)
                .copied()
                .unwrap_or(false);
            let snapshot_fact = RecentWindowSnapshot {
                pid: window.pid,
                app_name: window.app_name.clone(),
                title: facts.title.clone(),
                frame: facts.frame,
                is_on_screen: window.is_on_screen,
                is_minimized: facts.is_minimized,
                is_hidden: hidden,
            };
            self.recent_window_facts.insert(
                window.id,
                RecentWindowFact {
                    frame: facts.frame,
                    is_full_screen: facts.is_full_screen,
                    snapshot: snapshot_fact,
                },
            );
        }
        if let Ok(Some(focused)) = &snapshot.focused {
            let window = snapshot
                .windows_by_id
                .get(&focused.window_id)
                .cloned()
                .unwrap_or(Window {
                    id: focused.window_id,
                    pid: focused.pid,
                    app_name: None,
                    layer: spool_domain::WindowLayer::Normal,
                    is_on_screen: true,
                    snapshot: None,
                    cg_bounds: None,
                });
            self.recent_focused = Some(RecentFocusedWindow {
                window,
                facts: focused.facts.clone(),
                hidden: snapshot
                    .hidden_by_pid
                    .get(&focused.pid)
                    .copied()
                    .unwrap_or(false),
            });
        } else if matches!(snapshot.focused, Ok(None)) {
            self.recent_focused = None;
        }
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

    pub(crate) fn refresh_focused_if_initialized() {
        if let Some(cache) = SHARED.get() {
            cache.refresh_focused();
        }
    }

    /// Reserve the ordering sequence for one synchronous focus read.
    ///
    /// Take it before the AX read, then pass it to
    /// [`Self::note_live_focused`].
    pub(crate) fn reserve_focus_read_seq(&self) -> u64 {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.reserve_focus_read_seq()
    }

    /// Record a synchronous focus read as the retained background focus fact.
    ///
    /// Focus adoption may read the system focus directly — for example on the
    /// `ApplicationActivated` event — while the next snapshot generation is
    /// still being captured. Without this write-through the retained fact
    /// keeps naming the previous application, and the engine loop's pending
    /// fast path re-adopts it on the next tick, undoing the live answer.
    pub(crate) fn note_live_focused(&self, seq: u64, focused: Option<&LiveWindow>) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.replace_recent_focused(
            focused.map(|live| RecentFocusedWindow {
                window: live.window.clone(),
                // The event-time read deliberately skips the remaining AX
                // facts; every consumer of the retained fact needs only the
                // identity.
                facts: AXWindowFacts::default(),
                hidden: live.is_hidden,
            }),
            seq,
        );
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

    fn refresh_focused(&self) {
        let seq = self.reserve_focus_read_seq();
        let focused = capture_focused();
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.replace_focused(focused, seq);
    }

    pub(crate) fn recent_window_fact(&self, window_id: WindowId) -> Option<RecentWindowFact> {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.recent_window_fact(window_id)
    }

    pub(crate) fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<RecentWindowSnapshot> {
        self.recent_window_fact(window_id).map(|fact| fact.snapshot)
    }

    pub(crate) fn recent_focused_window(&self) -> Option<RecentFocusedWindow> {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.recent_focused_window()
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
    let real_window_counts = real_window_counts(&windows, own_pid);
    let mut pids = windows
        .iter()
        .map(|window| window.pid)
        .filter(|pid| *pid != own_pid && pid.0 > 0)
        .collect::<HashSet<_>>();
    let mut facts_by_window = HashMap::new();
    let mut errors_by_window = HashMap::new();
    let mut errors_by_pid = HashMap::new();
    let mut enumeration_gaps = Vec::new();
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
        if let Some(gap) = enumeration_gap(
            pid,
            real_window_counts.get(&pid).copied().unwrap_or(0),
            elements.len(),
        ) {
            enumeration_gaps.push(gap);
        }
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
    enumeration_gaps.sort_by_key(|gap| gap.pid);

    let focused = capture_focused();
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
        enumeration_gaps,
        hidden_by_pid,
        focused,
        capture_error: None,
    })
}

/// Real windows the WindowServer reports for each application.
///
/// Only normal-layer records with both extents at least
/// [`MIN_REAL_WINDOW_EXTENT`] count: a status-item strip or a shadow record is
/// not a window the user can see, and an application that owns only those is
/// genuinely windowless rather than unenumerated. Spool's own windows are
/// excluded, matching the rest of the capture.
fn real_window_counts(windows: &[Window], own_process: ProcessId) -> HashMap<ProcessId, usize> {
    let mut counts = HashMap::new();
    for window in windows {
        if window.pid == own_process || !is_real_window(window) {
            continue;
        }
        *counts.entry(window.pid).or_insert(0) += 1;
    }
    counts
}

fn is_real_window(window: &Window) -> bool {
    window.layer == spool_domain::WindowLayer::Normal
        && window.cg_bounds.is_some_and(|bounds| {
            bounds.size.width >= MIN_REAL_WINDOW_EXTENT
                && bounds.size.height >= MIN_REAL_WINDOW_EXTENT
        })
}

/// Whether one application's successful `AXWindows` read was an empty subset.
///
/// An empty array is only a gap when the WindowServer still reports real
/// windows for the application; otherwise the application really has none and
/// recording it would bury the signal under menubar agents.
fn enumeration_gap(
    pid: ProcessId,
    real_windows: usize,
    enumerated_windows: usize,
) -> Option<WindowEnumerationGap> {
    (real_windows > 0 && enumerated_windows == 0)
        .then_some(WindowEnumerationGap { pid, real_windows })
}

fn capture_focused() -> Result<Option<FocusedWindowSnapshot>, ReadError> {
    let Some((window_id, pid, element)) = accessibility::focused_window()? else {
        return Ok(None);
    };
    Ok(Some(focused_snapshot(
        window_id,
        pid,
        accessibility::read_facts(&element),
    )))
}

/// Identifying the focused window and reading its facts are separate reads.
///
/// A failed fact read must not throw away the window the user is actually
/// looking at: that would freeze focus adoption on the previous owner even
/// though the system focus was read fine. Unknown facts degrade to empty; the
/// backdrop already treats unknown coverage as "show" rather than "hide".
fn focused_snapshot(
    window_id: WindowId,
    pid: ProcessId,
    facts: Result<AXWindowFacts, ReadError>,
) -> FocusedWindowSnapshot {
    FocusedWindowSnapshot {
        window_id,
        pid,
        facts: facts.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FocusedWindowSnapshot, RecentFocusedWindow, RecentWindowFact, SnapshotCacheState,
        WindowEnumerationGap, WindowSnapshot, enumeration_gap, focused_snapshot,
        real_window_counts,
    };
    use spool_domain::{ProcessId, ReadError, RecentWindowSnapshot, Window, WindowId};

    /// The window identity and its AX facts are separate reads. A host whose
    /// AX can name the focused window but not read one of its attributes must
    /// still yield that window, or focus adoption freezes on the old owner.
    #[test]
    fn an_unreadable_focused_window_fact_keeps_the_window_identity() {
        let focused = focused_snapshot(
            WindowId(74),
            ProcessId(1019),
            Err(ReadError::Timeout("AX attribute AXTitle".into())),
        );
        assert_eq!(focused.window_id, WindowId(74));
        assert_eq!(focused.pid, ProcessId(1019));
        assert_eq!(
            focused.facts.frame, None,
            "unknown geometry must stay unknown, not be invented"
        );
    }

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
            enumeration_gaps: Vec::new(),
            hidden_by_pid: Default::default(),
            focused: Ok(None),
            capture_error: None,
        }
    }

    fn snapshot_with_recent_fact(
        window_id: WindowId,
        frame: spool_domain::Rect,
        full_screen: bool,
    ) -> WindowSnapshot {
        let mut snapshot = snapshot();
        snapshot.windows.push(Window {
            id: window_id,
            pid: ProcessId(1),
            app_name: None,
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        });
        snapshot
            .windows_by_id
            .insert(window_id, snapshot.windows[0].clone());
        snapshot.facts_by_window.insert(
            window_id,
            crate::accessibility::AXWindowFacts {
                frame: Some(frame),
                is_full_screen: full_screen,
                ..Default::default()
            },
        );
        snapshot
    }

    fn snapshot_with_focused(window_id: WindowId) -> WindowSnapshot {
        let mut snapshot = snapshot_with_recent_fact(
            window_id,
            spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0),
            false,
        );
        snapshot.focused = Ok(Some(FocusedWindowSnapshot {
            window_id,
            pid: ProcessId(1),
            facts: Default::default(),
        }));
        snapshot
    }

    fn retained_focused(window_id: WindowId) -> RecentFocusedWindow {
        RecentFocusedWindow {
            window: Window {
                id: window_id,
                pid: ProcessId(1),
                app_name: None,
                layer: spool_domain::WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            },
            facts: Default::default(),
            hidden: false,
        }
    }

    fn retained_focus_id(state: &SnapshotCacheState) -> Option<WindowId> {
        state
            .recent_focused_window()
            .map(|focused| focused.window.id)
    }

    fn focused_window(window_id: WindowId) -> FocusedWindowSnapshot {
        FocusedWindowSnapshot {
            window_id,
            pid: ProcessId(1),
            facts: Default::default(),
        }
    }

    /// The event-time reader (`ApplicationActivated`) and the notification
    /// reader (`AXFocusedWindowChanged`) share one retained slot. The one that
    /// *started* its AX read later owns the answer, even when the older read
    /// finishes last: writing back a result must not resurrect what the user
    /// already moved away from.
    #[test]
    fn an_older_focus_read_cannot_replace_a_newer_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        let newer = state.reserve_focus_read_seq();

        // The newer read finishes first and is adopted.
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
        // The older read finishes last; its answer is stale and must be
        // discarded, not written back.
        state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
        assert_eq!(
            retained_focus_id(&state),
            Some(WindowId(9)),
            "the late write from the older read must not undo the newer focus fact"
        );
    }

    /// When the reads complete in the order they started, each newer read
    /// still wins — the gate must not turn into "first write sticks".
    #[test]
    fn a_newer_focus_read_replaces_the_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
        let newer = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
        assert_eq!(retained_focus_id(&state), Some(WindowId(9)));
    }

    /// `Ok(None)` means "no application holds focus" and clears the retained
    /// fact — but only when it comes from a read at least as new as the one
    /// the retained fact came from.
    #[test]
    fn an_older_empty_focus_read_cannot_clear_a_newer_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        let newer = state.reserve_focus_read_seq();
        state.replace_focused(Ok(Some(focused_window(WindowId(9)))), newer);
        state.replace_focused(Ok(None), older);
        assert_eq!(
            retained_focus_id(&state),
            Some(WindowId(9)),
            "a stale empty read must not erase a newer focus fact"
        );

        let current = state.reserve_focus_read_seq();
        state.replace_focused(Ok(None), current);
        assert_eq!(
            retained_focus_id(&state),
            None,
            "an empty read at least as new as the retained fact clears it"
        );
    }

    /// The engine loop re-reads the retained focus fact on every tick while a
    /// snapshot generation is pending. A synchronous read (the
    /// `ApplicationActivated` fast path) must be able to replace that fact, or
    /// the loop re-adopts the previous application and undoes the live answer.
    #[test]
    fn a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot_with_focused(WindowId(7))));
        state.consume();
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(7)),
            "a published generation seeds the retained focus fact"
        );

        // The next generation is not ready yet.
        assert!(state.prepare().is_none());
        let seq = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), seq);
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(9)),
            "the live read must win over the older published fact"
        );
    }

    #[test]
    fn a_denied_capture_surfaces_as_a_global_accessibility_error() {
        let snapshot = std::sync::Arc::new(WindowSnapshot::failed(ReadError::AccessibilityDenied));
        assert_eq!(
            snapshot.as_result().unwrap_err(),
            ReadError::AccessibilityDenied,
            "the process losing Accessibility must still fail the whole read"
        );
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
    fn recent_window_fact_survives_snapshot_invalidation() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0),
                true
            )
        ));
        state.invalidate();
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            Some(RecentWindowFact {
                frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                is_full_screen: true,
                snapshot: RecentWindowSnapshot {
                    pid: ProcessId(1),
                    app_name: None,
                    title: None,
                    frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                    is_on_screen: true,
                    is_minimized: false,
                    is_hidden: false,
                },
            }),
            "the last known per-window fact must remain readable after invalidation"
        );
        assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
    }

    #[test]
    fn recent_window_fact_uses_the_latest_published_generation() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let first = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            first,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0),
                true
            )
        ));
        state.consume();
        assert!(state.prepare().is_none());
        let second = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            second,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0),
                false
            )
        ));
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            Some(RecentWindowFact {
                frame: Some(spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0)),
                is_full_screen: false,
                snapshot: RecentWindowSnapshot {
                    pid: ProcessId(1),
                    app_name: None,
                    title: None,
                    frame: Some(spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0)),
                    is_on_screen: true,
                    is_minimized: false,
                    is_hidden: false,
                },
            }),
            "a newer published generation must replace the remembered fact"
        );
    }

    #[test]
    fn recent_window_fact_is_unknown_before_any_snapshot() {
        let state = SnapshotCacheState::default();
        assert_eq!(state.recent_window_fact(WindowId(7)), None);
    }

    #[test]
    fn focused_fact_refresh_does_not_require_a_full_snapshot_generation() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts {
                    frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                    ..Default::default()
                },
            })),
            seq,
        );
        let focused = state.recent_focused_window().expect("focused fact");
        assert_eq!(focused.window.id, WindowId(8));
        assert_eq!(
            focused.facts.frame,
            Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0))
        );
        assert!(
            state.next_refresh().is_none(),
            "an explicit focused refresh must not enqueue a full snapshot generation"
        );
    }

    #[test]
    fn focused_fact_refresh_keeps_the_last_known_focus_when_capture_fails() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts::default(),
            })),
            seq,
        );
        let failed = state.reserve_focus_read_seq();
        state.replace_focused(
            Err(ReadError::Unavailable("synthetic refusal".into())),
            failed,
        );
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(8)),
            "a failed focused refresh must not erase a usable prior fact"
        );
    }

    #[test]
    fn focused_fact_invalidation_keeps_the_last_known_focus() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts::default(),
            })),
            seq,
        );
        state.invalidate();
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(8)),
            "snapshot invalidation must not erase the background focused fact"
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

    fn cg_window(
        id: u32,
        pid: i32,
        layer: spool_domain::WindowLayer,
        bounds: spool_domain::Rect,
    ) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: None,
            layer,
            is_on_screen: false,
            snapshot: None,
            cg_bounds: Some(bounds),
        }
    }

    /// `AXWindows` lists only the active Space's windows, so an application
    /// whose windows are elsewhere answers empty without an error. The
    /// generation must mark that application as unenumerated — but only when
    /// the WindowServer still shows it owns a real window, or every menubar
    /// agent would be reported on every snapshot.
    #[test]
    fn an_empty_enumeration_over_real_windows_is_recorded_as_unenumerated() {
        let windows = [
            cg_window(
                1,
                7,
                spool_domain::WindowLayer::Normal,
                spool_domain::Rect::new(0.0, 0.0, 900.0, 600.0),
            ),
            // A per-application helper strip, not a window the user sees.
            cg_window(
                2,
                8,
                spool_domain::WindowLayer::Normal,
                spool_domain::Rect::new(0.0, 0.0, 1920.0, 30.0),
            ),
            cg_window(
                3,
                9,
                spool_domain::WindowLayer::Floating,
                spool_domain::Rect::new(10.0, 10.0, 200.0, 200.0),
            ),
            cg_window(
                4,
                999,
                spool_domain::WindowLayer::Normal,
                spool_domain::Rect::new(0.0, 0.0, 500.0, 500.0),
            ),
        ];

        let counts = real_window_counts(&windows, ProcessId(999));
        assert_eq!(counts.get(&ProcessId(7)), Some(&1));
        assert!(
            !counts.contains_key(&ProcessId(8)),
            "a 1920×30 status strip is not evidence of a real window"
        );
        assert!(
            !counts.contains_key(&ProcessId(9)),
            "a non-normal layer is not a real application window"
        );
        assert!(
            !counts.contains_key(&ProcessId(999)),
            "Spool's own windows are excluded like everywhere else in the capture"
        );

        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 0),
            Some(WindowEnumerationGap {
                pid: ProcessId(7),
                real_windows: 1,
            }),
            "an empty AXWindows over a real window is a gap, not a windowless application"
        );
        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 1),
            None,
            "enumerating any window proves the application was enumerated"
        );
        assert_eq!(
            enumeration_gap(ProcessId(8), 0, 0),
            None,
            "an application the WindowServer gives no real window is genuinely windowless"
        );
    }
}
