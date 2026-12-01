//! Background CG/AX window snapshot shared by desktop readers.

mod budget;
mod types;

use budget::{
    ApplicationResponsiveness, GenerationBudget, PidBudget, SNAPSHOT_PID_BUDGET, read_timeout,
    waited_out_its_slice,
};
#[cfg(test)]
use budget::{SNAPSHOT_GENERATION_BUDGET, UNRESPONSIVE_MAX_COOLDOWN, unresponsive_cooldown};
use types::RefreshRequest;
pub(crate) use types::{
    EnumerationGapReason, FocusedWindowSnapshot, InvalidationScope, RecentFocusedWindow,
    RecentWindowFact, WindowEnumerationGap, WindowSnapshot,
};

use crate::accessibility::{self, AXWindowFacts};
use crate::cg;
use spool_domain::{
    LiveWindow, ProcessId, ReadError, RecentWindowSnapshot, Window, WindowFactAge, WindowId,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const INITIAL_SNAPSHOT_WAIT: Duration = Duration::from_millis(750);

/// Debug-only system-probe seam: hold every snapshot generation for this long
/// before it publishes.
///
/// The appeared-window fast path exists because one unresponsive application
/// can make a whole-session capture take over a second, during which the
/// reconcile gate stays shut. That state is not reproducible on demand -- it
/// needs a system process that stops answering Accessibility -- so the
/// real-machine check injects the same stall instead of waiting for it.
/// Compiled out of release builds; bounded so a typo cannot wedge a debug
/// daemon for a minute.
#[cfg(debug_assertions)]
const CAPTURE_STALL_ENV: &str = "SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS";

#[cfg(debug_assertions)]
fn system_probe_capture_stall() -> Option<Duration> {
    let milliseconds = std::env::var(CAPTURE_STALL_ENV)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    (1..=5_000)
        .contains(&milliseconds)
        .then(|| Duration::from_millis(milliseconds))
}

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

/// Skip `AXWindows` for applications the inventory proves have no on-screen
/// window.
///
/// Disabled until a real-machine comparison confirms CoreGraphics'
/// `kCGWindowIsOnscreen` agrees with what `AXWindows` would return (spec §6):
/// there is one contrary record from a CLI process, so the skip must stay an
/// independently revertible optimisation, never a correctness premise. Turn it
/// on only after the dual-display and cross-Space probe shows no counterexample.
/// Skipping does not change semantics: the skipped windows are not on-screen,
/// so they are never layout-writable, and their facts are retained either way.
const SKIP_OFFSCREEN_AX_ENUMERATION: bool = false;

/// Whether this application's `AXWindows` read is structurally guaranteed to be
/// empty and may be skipped.
///
/// Takes the gate as an argument so the disabled default can be tested without
/// turning it on.
fn skips_ax_enumeration(prefilter_enabled: bool, on_screen_windows: usize) -> bool {
    prefilter_enabled && on_screen_windows == 0
}

/// One window's Accessibility facts and the generation that read them.
///
/// This is the ledger ADR-0034 makes the only per-WindowID record of retained
/// facts: it advances only on an accepted generation, never on a failed one,
/// and its `pid` lets the publisher recognise a WindowID the system reused.
#[derive(Debug, Clone)]
struct RetainedWindowFacts {
    pid: ProcessId,
    facts: AXWindowFacts,
    read_generation: u64,
}

#[derive(Debug, Default)]
struct SnapshotCacheState {
    snapshot: Option<Arc<WindowSnapshot>>,
    /// Retained-fact ledger, keyed by WindowID.
    retained_window_facts: HashMap<WindowId, RetainedWindowFacts>,
    /// Projection of the ledger refreshed from the newest accepted
    /// generation's inventory. Kept separately so a failed generation, whose
    /// inventory is empty, cannot erase facts the user can still see.
    recent_window_facts: HashMap<WindowId, RecentWindowFact>,
    recent_focused: Option<RecentFocusedWindow>,
    /// Sequence of the newest focus read whose result was adopted. Sequences
    /// are handed out when a read *starts*, so a slower, older read cannot
    /// overwrite a newer answer that already landed.
    adopted_focus_read_seq: u64,
    next_focus_read_seq: u64,
    /// Every invalidation, whatever its scope. A generation whose facts were
    /// read before the newest entry is not the newest possible answer, so the
    /// Engine Loop still waits for the next one (see [`Self::prepare`]).
    latest_invalidation: u64,
    /// The newest invalidation whose scope can change the *inventory*: a Space
    /// or display change, or an application whose window set changed. Only
    /// these make a published generation unreadable, because only these can
    /// make a window exist or vanish behind the reader's back.
    latest_inventory_invalidation: u64,
    /// Invalidations that arrived since the in-flight generation was
    /// scheduled, with the sequence they were assigned. Publishing uses them to
    /// retire the facts that were read before the change instead of throwing
    /// away the whole generation.
    invalidation_log: Vec<(u64, InvalidationScope)>,
    next_request: u64,
    in_flight: Option<RefreshRequest>,
    completed_request: u64,
    completed_invalidation: u64,
    completed_inventory_invalidation: u64,
    consumed_request: u64,
}

impl SnapshotCacheState {
    fn schedule_refresh(&mut self) {
        if self.in_flight.is_none() {
            self.next_request += 1;
            self.in_flight = Some(RefreshRequest {
                id: self.next_request,
                invalidation_epoch: self.latest_invalidation,
                inventory_invalidation_epoch: self.latest_inventory_invalidation,
            });
            // Everything already recorded is covered by this request's epochs;
            // only changes that arrive while the pass runs matter to publish.
            self.invalidation_log.clear();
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

    fn invalidate(&mut self, scope: InvalidationScope) {
        self.latest_invalidation += 1;
        if scope.changes_inventory() {
            self.latest_inventory_invalidation = self.latest_invalidation;
        }
        self.invalidation_log
            .push((self.latest_invalidation, scope));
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
        if self.completed_inventory_invalidation < self.latest_inventory_invalidation {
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

    /// Publish one generation and advance the retained-fact ledger.
    ///
    /// Returns `false` when an inventory-scoped change arrived after this pass
    /// was scheduled; that case leaves the ledger, ages and projection
    /// untouched (ADR-0034). A change scoped to one application or window does
    /// not refuse the pass: it retires only the facts read before it. A failed generation (`capture_error`) is still published so
    /// `current()` can report the error, but its empty inventory never prunes
    /// the ledger: an unreadable inventory is not proof that every window is
    /// gone.
    fn publish(&mut self, request: RefreshRequest, mut snapshot: WindowSnapshot) -> bool {
        // Only an inventory-scoped change makes a finished pass unusable: its
        // window list may no longer describe the system. A change scoped to one
        // application or window is retired per fact instead of discarding the
        // work the pass already did.
        if request.inventory_invalidation_epoch < self.latest_inventory_invalidation {
            return false;
        }
        snapshot.request_id = request.id;
        snapshot.invalidation_epoch = request.invalidation_epoch;
        if snapshot.capture_error.is_none() {
            self.retire_superseded_facts(&mut snapshot, request.invalidation_epoch);
            self.refresh_retained_facts(request.id, &mut snapshot);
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
        self.completed_inventory_invalidation = request.inventory_invalidation_epoch;
        self.in_flight = None;
        self.invalidation_log.clear();
        if request.invalidation_epoch < self.latest_invalidation {
            // A change arrived while this pass ran, so at least one fact was
            // retired above. Nothing else would read it again on a quiet
            // desktop: the daemon's next `prepare` would, but a command reader
            // (`spool status`, `live_window`) never schedules a refresh. Keep
            // one generation in flight until a pass covers every change.
            self.schedule_refresh();
        }
        true
    }

    /// Retire every fact that a change arriving during the pass has superseded.
    ///
    /// The fact is removed from `facts_by_window`, so `refresh_retained_facts`
    /// keeps the window on the retained ledger and marks it `Retained`: the
    /// older value stays visible to diagnostics but never reaches layout as a
    /// current fact (ADR-0034). Facts read after the change stay current, which
    /// is why the pass no longer has to be thrown away.
    fn retire_superseded_facts(&self, snapshot: &mut WindowSnapshot, since: u64) {
        let mut retired: HashSet<WindowId> = HashSet::new();
        for (seq, scope) in self.invalidation_log.iter().filter(|(seq, _)| *seq > since) {
            match scope {
                // An inventory change during the pass refuses the publish, so
                // there is nothing to age per fact here.
                InvalidationScope::Inventory => {}
                InvalidationScope::Application(pid) => {
                    for window in &snapshot.windows {
                        if window.pid == *pid && was_read_before(snapshot, window.id, *seq) {
                            retired.insert(window.id);
                        }
                    }
                }
                InvalidationScope::Window(window_id) => {
                    if was_read_before(snapshot, *window_id, *seq) {
                        retired.insert(*window_id);
                    }
                }
            }
        }
        for window_id in retired {
            snapshot.facts_by_window.remove(&window_id);
            snapshot.facts_read_seq.remove(&window_id);
        }
    }

    /// Advance the ledger, age every inventory window and rebuild the
    /// diagnostic projection for one accepted generation.
    ///
    /// The inventory read succeeded, so its absences are facts: a WindowID no
    /// longer in the inventory is deleted, and a WindowID now owned by another
    /// PID is treated as reuse and dropped rather than inheriting the previous
    /// window's title and frame. Everything this generation did not re-read is
    /// retained at its recorded generation.
    fn refresh_retained_facts(&mut self, generation: u64, snapshot: &mut WindowSnapshot) {
        let inventory: HashMap<WindowId, ProcessId> = snapshot
            .windows
            .iter()
            .map(|window| (window.id, window.pid))
            .collect();

        let mut ledger = HashMap::with_capacity(inventory.len());
        for (window_id, pid) in &inventory {
            if let Some(facts) = snapshot.facts_by_window.get(window_id) {
                ledger.insert(
                    *window_id,
                    RetainedWindowFacts {
                        pid: *pid,
                        facts: facts.clone(),
                        read_generation: generation,
                    },
                );
            } else if let Some(previous) = self.retained_window_facts.get(window_id) {
                // Same WindowID, same owner: the generation simply did not
                // enumerate it. A different owner means the system reused the
                // ID, which is not the same window.
                if previous.pid == *pid {
                    ledger.insert(*window_id, previous.clone());
                }
            }
        }
        // Replacing wholesale is what prunes: anything absent from the ledger
        // is absent from the successful inventory.
        self.retained_window_facts = ledger;

        snapshot.facts_age_by_window.clear();
        let mut projection = HashMap::with_capacity(self.retained_window_facts.len());
        for window in &snapshot.windows {
            let Some(retained) = self.retained_window_facts.get(&window.id) else {
                continue;
            };
            let facts_age = if snapshot.facts_by_window.contains_key(&window.id) {
                WindowFactAge::Current { generation }
            } else {
                WindowFactAge::Retained {
                    generation: retained.read_generation,
                }
            };
            snapshot.facts_age_by_window.insert(window.id, facts_age);
            let hidden = snapshot
                .hidden_by_pid
                .get(&window.pid)
                .copied()
                .unwrap_or(false);
            projection.insert(
                window.id,
                RecentWindowFact {
                    frame: retained.facts.frame,
                    is_full_screen: retained.facts.is_full_screen,
                    snapshot: RecentWindowSnapshot {
                        // Inventory and AppKit fields are refreshed from this
                        // generation; only the Accessibility fields can be old.
                        pid: window.pid,
                        app_name: window.app_name.clone(),
                        title: retained.facts.title.clone(),
                        frame: retained.facts.frame,
                        is_on_screen: window.is_on_screen,
                        is_minimized: retained.facts.is_minimized,
                        is_hidden: hidden,
                        facts_age,
                    },
                },
            );
        }
        self.recent_window_facts = projection;
    }

    fn abandon_stale_refresh(&mut self) {
        self.in_flight = None;
        self.schedule_refresh();
    }

    fn current_invalidation_seq(&self) -> u64 {
        self.latest_invalidation
    }
}

fn was_read_before(snapshot: &WindowSnapshot, window_id: WindowId, seq: u64) -> bool {
    snapshot
        .facts_read_seq
        .get(&window_id)
        .is_some_and(|read| *read < seq)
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

    pub(crate) fn invalidate_if_initialized(scope: InvalidationScope) {
        if let Some(cache) = SHARED.get() {
            cache.invalidate(scope);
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

    pub(crate) fn invalidate(&self, scope: InvalidationScope) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.invalidate(scope);
        drop(state);
        self.shared.ready.notify_all();
    }

    fn refresh_focused(&self) {
        let seq = self.reserve_focus_read_seq();
        let focused = capture_focused_within(accessibility::default_messaging_timeout());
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

    fn current_invalidation_seq(&self) -> u64 {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.current_invalidation_seq()
    }

    fn run(&self) {
        let mut responsiveness = ApplicationResponsiveness::default();
        // The application the previous generation ran out of time at, so the
        // next one resumes there instead of always starting at the lowest PID.
        let mut resume_at: Option<ProcessId> = None;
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

            let snapshot = capture(
                &|| self.current_invalidation_seq(),
                &mut responsiveness,
                &mut resume_at,
            )
            .unwrap_or_else(WindowSnapshot::failed);
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let accepted = state.publish(request, snapshot);
            if accepted {
                drop(state);
                self.shared.ready.notify_all();
            } else {
                state.abandon_stale_refresh();
            }
        }
    }
}

/// The Accessibility and AppKit reads one capture generation makes.
///
/// Behind a port so the generation's time budget and the dormancy policy can
/// be exercised deterministically: a fake can make one application time out
/// without a real Accessibility round trip or a real wall-clock wait, and the
/// injected clock makes the elapsed generation time an assertion rather than a
/// measurement.
trait GenerationReads {
    type Window;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool;
    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError>;
    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool>;
    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError>;
    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError>;
    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError>;
    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError>;
}

/// The real Accessibility and AppKit reads.
struct SystemReads;

impl GenerationReads for SystemReads {
    type Window = accessibility::WindowElement;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool {
        super::appkit::app_is_hidden(pid.0)
    }

    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        super::appkit::bundle_identifier(pid.0).map_err(ReadError::Platform)
    }

    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool> {
        accessibility::application_is_hidden_within(pid, timeout)
    }

    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError> {
        accessibility::window_elements_within(pid, timeout)
    }

    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError> {
        accessibility::window_id_within(window, timeout)
    }

    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError> {
        accessibility::read_facts_within(window, timeout)
    }

    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
        capture_focused_within(timeout)
    }
}

fn capture(
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError> {
    // Debug-only system-probe injection: emulate the generation whose
    // `AXWindows` read is stuck on an unresponsive process. The check is
    // compiled out of release builds.
    #[cfg(debug_assertions)]
    if let Some(stall) = system_probe_capture_stall() {
        thread::sleep(stall);
    }
    if !accessibility::accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    capture_with(
        cg::enumerate_all,
        &mut SystemReads,
        &|| Instant::now(),
        current_invalidation_seq,
        responsiveness,
        resume_at,
    )
}

/// One generation, with the WindowServer inventory read injected.
///
/// The generation's clock starts *before* the inventory, because that read is
/// part of what the reconcile gate waits on. It cannot be interrupted, so its
/// elapsed time is charged to [`SNAPSHOT_GENERATION_BUDGET`] and merely leaves
/// less time for the applications.
fn capture_with<W, F>(
    enumerate: F,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError>
where
    F: FnOnce() -> Result<Vec<Window>, ReadError>,
{
    let budget = GenerationBudget::new(clock());
    let inventory_started = clock();
    let windows = enumerate()?;
    let inventory_elapsed = clock().saturating_duration_since(inventory_started);
    let mut snapshot = capture_generation(
        windows,
        reads,
        clock,
        current_invalidation_seq,
        responsiveness,
        resume_at,
        budget,
    )?;
    snapshot.inventory_elapsed = inventory_elapsed;
    Ok(snapshot)
}

/// Read one generation's facts within [`SNAPSHOT_GENERATION_BUDGET`].
///
/// Applications are read in PID order, starting at `resume_at` (the
/// application a previous generation ran out of time at) and wrapping around,
/// so the applications late in the order cannot stay unread generation after
/// generation. Each application's reads are bounded by [`SNAPSHOT_PID_BUDGET`]
/// and by the generation's remaining time, so one unresponsive process can
/// neither hold the generation nor starve every application behind it. An
/// application whose read is abandoned keeps its retained facts and is reported
/// as an [`EnumerationGapReason::UnresponsiveRead`] gap; its window facts stay
/// in the ledger at their previous generation (ADR-0032/ADR-0034).
fn capture_generation<W>(
    windows: Vec<Window>,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
    budget: GenerationBudget,
) -> Result<WindowSnapshot, ReadError> {
    let own_pid = ProcessId(std::process::id() as i32);
    let real_window_counts = real_window_counts(&windows, own_pid);
    let on_screen_window_counts = on_screen_window_counts(&windows, own_pid);
    let pids = windows
        .iter()
        .map(|window| window.pid)
        .filter(|pid| *pid != own_pid && pid.0 > 0)
        .collect::<HashSet<_>>();
    let mut facts_by_window = HashMap::new();
    let mut facts_read_seq = HashMap::new();
    let mut errors_by_window = HashMap::new();
    let mut errors_by_pid = HashMap::new();
    let mut enumeration_gaps = Vec::new();
    let mut hidden_by_pid = HashMap::new();
    let mut bundle_ids_by_pid = HashMap::new();
    responsiveness.retain(&pids);
    let mut pids = pids.into_iter().collect::<Vec<_>>();
    pids.sort();
    // Resume where the previous generation ran out of time and wrap around, so
    // a fixed PID order cannot leave the same applications unread generation
    // after generation.
    let start = resume_at
        .map(|previous| pids.partition_point(|pid| *pid < previous))
        .unwrap_or(0);
    pids.rotate_left(start);
    // The application this generation could not finish, carried to the next
    // one. `None` means every application was read.
    let mut next_resume: Option<ProcessId> = None;

    for pid in pids {
        // Taken before the first read so any invalidation that lands while
        // this application is being read retires its facts at publish.
        let read_seq = current_invalidation_seq();
        let real_windows = real_window_counts.get(&pid).copied().unwrap_or(0);
        let on_screen_windows = on_screen_window_counts.get(&pid).copied().unwrap_or(0);
        let appkit_hidden = reads.app_is_hidden(pid);
        // One AppKit read per pid per generation. This is the shared per-pid
        // application fact cache; rules and multi-display ownership both read
        // it through the `WindowReading` port (no second read path).
        bundle_ids_by_pid.insert(pid, reads.bundle_identifier(pid));

        // An application with no Normal-layer window of real extent anywhere
        // in the session has no layout-writable window, so per-window facts
        // cannot matter. This is a structural property of the session-wide
        // inventory (ADR-0034 §1), not the display-scoped on-screen flag the
        // disabled prefilter below depends on: menu-bar agents, status-item
        // owners and shadow-only helpers hit it, and each otherwise costs an
        // `AXWindows` round trip in every generation (21 of 49 applications on
        // the 2026-11-25 measurement host). `CursorUIViewService` does *not*
        // hit it — the inventory reports real windows for it — so it relies on
        // the dormancy rule below.
        if real_windows == 0 {
            hidden_by_pid.insert(pid, appkit_hidden);
            continue;
        }

        // One of its real windows is on-screen again, so the read that was
        // structurally pointless is worth another attempt.
        responsiveness.wake_if_visible(pid, on_screen_windows, clock());

        if responsiveness.is_dormant(pid) {
            // It has never yielded a window element and none of its real
            // windows is on-screen: `AXWindows` cannot return a layout-writable
            // window. Reading it would only spend the generation's budget.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        if !responsiveness.may_read(pid, clock()) {
            // A recent read burned its messaging timeout. Paying another one
            // in every generation is what let one unresponsive process
            // dominate the capture; its facts stay retained instead.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        // The generation is spent. An unread application is not unresponsive,
        // so it gets no gap: its facts simply stay retained for the next
        // generation, which starts as soon as this one publishes. It does
        // become the next generation's starting point.
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }

        // The application's slice is fixed here, before its first read: a slow
        // attribute cannot buy it a second timeout for the next one. A slice
        // clipped by the generation's remaining time is not the application's
        // own fault, so it is never evidence of an unresponsive process.
        let pid_had_full_slice = budget.remaining(clock()) >= SNAPSHOT_PID_BUDGET;
        let pid_budget = PidBudget::new(clock(), budget);
        // A slow `AXHidden` alone is not enough to call the application
        // unresponsive: it is one attribute, and an application that is busy
        // minimizing may miss it while still enumerating its windows fine. The
        // AppKit value is the fallback the old code OR-ed in anyway.
        let hidden_timeout = read_timeout(pid_budget, budget, clock());
        let hidden_started = clock();
        let ax_hidden = reads.application_is_hidden(pid, hidden_timeout);
        let hidden_waited = clock().saturating_duration_since(hidden_started);
        hidden_by_pid.insert(pid, appkit_hidden || ax_hidden.unwrap_or(false));
        if skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, on_screen_windows) {
            // The read would be structurally empty. These windows are on
            // another Space (or off-screen), so they are not layout-writable
            // and their facts stay retained either way.
            if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, 0) {
                enumeration_gaps.push(gap);
            }
            continue;
        }
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }
        // The application spent its whole slice on `AXHidden` without
        // answering, so the reads that produce the facts cannot run. That is
        // the same evidence a timed-out `AXWindows` gives.
        if pid_budget.exhausted(clock()) {
            // A slice clipped by the generation is not evidence about the
            // application: it is simply this generation's last one, and the
            // next generation starts with it.
            if pid_had_full_slice {
                if waited_out_its_slice(hidden_waited, hidden_timeout) {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                }
                enumeration_gaps.push(WindowEnumerationGap {
                    pid,
                    real_windows,
                    on_screen_windows,
                    enumerated_windows: 0,
                    reason: EnumerationGapReason::UnresponsiveRead,
                });
            } else {
                next_resume.get_or_insert(pid);
            }
            continue;
        }
        let elements_timeout = read_timeout(pid_budget, budget, clock());
        let elements_started = clock();
        let elements = match reads.window_elements(pid, elements_timeout) {
            Ok(elements) => {
                responsiveness.record_success(pid, elements.len(), clock());
                elements
            }
            Err(error) => {
                // `AXWindows` is the read that produces the facts. A read is
                // only evidence of an unresponsive process when it used the
                // application's own remaining slice; a read cut short by the
                // generation's remaining time is not the application's fault,
                // and `kAXErrorCannotComplete` comes back in well under a
                // millisecond and stays on the normal retry path.
                let waited = clock().saturating_duration_since(elements_started);
                if matches!(error, ReadError::Timeout(_))
                    && pid_had_full_slice
                    && waited_out_its_slice(waited, elements_timeout)
                {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                    // The read was abandoned, so this generation has no fact
                    // for it. Say so once, with the same shape a skipped
                    // application gets, instead of leaving readers to infer it
                    // from a missing key.
                    enumeration_gaps.push(WindowEnumerationGap {
                        pid,
                        real_windows,
                        on_screen_windows,
                        enumerated_windows: 0,
                        reason: EnumerationGapReason::UnresponsiveRead,
                    });
                }
                if budget.expired(clock()) {
                    next_resume.get_or_insert(pid);
                }
                errors_by_pid.insert(pid, error);
                continue;
            }
        };
        if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, elements.len()) {
            enumeration_gaps.push(gap);
        }
        for element in elements {
            // The budget can run out between two windows of the same
            // application (an unresponsive window is expensive even when the
            // application element answered). Stop rather than overrun, and
            // resume this application next generation.
            let id_timeout = read_timeout(pid_budget, budget, clock());
            if id_timeout.is_zero() {
                next_resume.get_or_insert(pid);
                break;
            }
            match reads.window_id(&element, id_timeout) {
                Ok(Some(window_id)) => {
                    let facts_timeout = read_timeout(pid_budget, budget, clock());
                    if facts_timeout.is_zero() {
                        next_resume.get_or_insert(pid);
                        break;
                    }
                    match reads.read_facts(&element, facts_timeout) {
                        Ok(facts) => {
                            facts_by_window.insert(window_id, facts);
                            facts_read_seq.insert(window_id, read_seq);
                        }
                        Err(error) => {
                            errors_by_window.insert(window_id, error);
                        }
                    }
                }
                Ok(None) => {}
                // Without a window id the fact cannot be keyed; the read is
                // simply missing this generation.
                Err(_) => {}
            }
        }
    }
    // Carry the application this generation could not finish to the next one.
    *resume_at = next_resume;
    enumeration_gaps.sort_by_key(|gap| gap.pid);

    // Focus is one user-facing application and normally answers at once. It is
    // still bounded: if the generation has no time left, report a timeout so
    // the publisher keeps the previous focus fact instead of adopting an
    // unknown one.
    let focused = if budget.expired(clock()) {
        Err(ReadError::Timeout(
            "AX focus read after the capture generation budget".into(),
        ))
    } else {
        reads.focused(budget.remaining(clock()))
    };
    let windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();

    Ok(WindowSnapshot {
        captured_at: clock(),
        request_id: 0,
        invalidation_epoch: 0,
        windows,
        windows_by_id,
        facts_by_window,
        facts_read_seq,
        facts_age_by_window: HashMap::new(),
        errors_by_window,
        errors_by_pid,
        enumeration_gaps,
        hidden_by_pid,
        bundle_ids_by_pid,
        focused,
        capture_error: None,
        inventory_elapsed: Duration::ZERO,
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

/// Real windows the WindowServer reports on-screen right now.
///
/// `AXWindows` only covers this set; an application absent from it has no
/// layout-writable window this generation. Only `is_on_screen` is used, never a
/// Space attribution: which Space a window is on stays a live read.
fn on_screen_window_counts(
    windows: &[Window],
    own_process: ProcessId,
) -> HashMap<ProcessId, usize> {
    let mut counts = HashMap::new();
    for window in windows {
        if window.pid == own_process || !window.is_on_screen || !is_real_window(window) {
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

/// Whether one application's successful `AXWindows` read covered fewer windows
/// than the inventory reports on-screen.
///
/// A gap is only recorded when the WindowServer still reports real windows for
/// the application; otherwise the application really has none and recording it
/// would bury the signal under menubar agents. The enumeration count is a
/// heuristic: `AXWindows` can list panels that are not real windows, so
/// [`EnumerationGapReason::PartialEnumeration`] is diagnostic only and never
/// deletes or downgrades a fact.
fn enumeration_gap(
    pid: ProcessId,
    real_windows: usize,
    on_screen_windows: usize,
    enumerated_windows: usize,
) -> Option<WindowEnumerationGap> {
    if real_windows == 0 {
        return None;
    }
    let reason = if enumerated_windows == 0 {
        if on_screen_windows == 0 {
            EnumerationGapReason::NoOnScreenWindow
        } else {
            EnumerationGapReason::EmptyOnScreenEnumeration
        }
    } else if enumerated_windows < on_screen_windows {
        EnumerationGapReason::PartialEnumeration
    } else {
        return None;
    };
    Some(WindowEnumerationGap {
        pid,
        real_windows,
        on_screen_windows,
        enumerated_windows,
        reason,
    })
}

fn capture_focused_within(timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
    let Some((window_id, pid, element)) = accessibility::focused_window_within(timeout)? else {
        return Ok(None);
    };
    Ok(Some(focused_snapshot(
        window_id,
        pid,
        accessibility::read_facts_within(&element, timeout),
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
mod tests;
