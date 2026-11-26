//! Background CG/AX window snapshot shared by desktop readers.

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

/// Why one application's `AXWindows` read did not cover its on-screen windows.
///
/// `AXWindows` only lists windows WindowServer reports on-screen on the
/// displayed Spaces, so a missing window is never evidence that it is gone.
/// The reason only explains where the retained facts came from; no reason
/// deletes facts or guesses a Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumerationGapReason {
    /// The application owns real windows but none of them is on-screen this
    /// generation: they are on another Space, minimized, or hidden.
    NoOnScreenWindow,
    /// The application has on-screen windows and `AXWindows` succeeded with an
    /// empty array: the enumeration has not caught up with the Space yet.
    EmptyOnScreenEnumeration,
    /// `AXWindows` enumerated some, but fewer than the on-screen real windows
    /// the inventory reports. The count is a heuristic (Accessibility can list
    /// panels that are not real windows), so it is only a diagnostic signal.
    PartialEnumeration,
    /// A recent read of this application timed out and the bounded cooldown
    /// has not elapsed, so no Accessibility round trip was paid this
    /// generation. Its facts are retained; they are not current.
    UnresponsiveRead,
}

impl EnumerationGapReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NoOnScreenWindow => "no_on_screen_window",
            Self::EmptyOnScreenEnumeration => "empty_on_screen_enumeration",
            Self::PartialEnumeration => "partial_enumeration",
            Self::UnresponsiveRead => "unresponsive_read",
        }
    }
}

/// One application `AXWindows` did not enumerate even though it owns windows.
///
/// Accessibility filters `AXWindows` to the windows WindowServer reports
/// on-screen on the *displayed* Spaces. An application whose windows are all on
/// another Space (or minimized) answers with an empty array and no error, so an
/// empty read is "not enumerated this generation", never "owns no window".
/// Keeping that apart from `errors_by_pid` preserves ADR-0032's rule that a
/// missing fact is not a failed read: the windows keep their degraded
/// `LiveWindow` shape instead of failing the whole batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowEnumerationGap {
    pub(crate) pid: ProcessId,
    /// Real windows the WindowServer still reports for this application across
    /// every Space.
    pub(crate) real_windows: usize,
    /// Real windows the WindowServer reports on-screen this generation.
    pub(crate) on_screen_windows: usize,
    /// Window elements the successful `AXWindows` read returned.
    pub(crate) enumerated_windows: usize,
    pub(crate) reason: EnumerationGapReason,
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

#[derive(Debug)]
pub(crate) struct WindowSnapshot {
    #[allow(dead_code)]
    pub(crate) captured_at: Instant,
    pub(crate) request_id: u64,
    pub(crate) invalidation_epoch: u64,
    pub(crate) windows: Vec<Window>,
    pub(crate) windows_by_id: HashMap<WindowId, Window>,
    pub(crate) facts_by_window: HashMap<WindowId, AXWindowFacts>,
    /// The invalidation sequence each fact was read at. `publish` retires a
    /// fact whose sequence is older than a matching invalidation that arrived
    /// during the pass, instead of discarding the whole pass.
    pub(crate) facts_read_seq: HashMap<WindowId, u64>,
    /// Age of every inventory window's facts. Filled by `publish`, not by
    /// `capture`: only the publisher knows the generation and the ledger.
    /// Current facts are in `facts_by_window`; retained ones are not, and must
    /// not reach layout.
    pub(crate) facts_age_by_window: HashMap<WindowId, WindowFactAge>,
    pub(crate) errors_by_window: HashMap<WindowId, ReadError>,
    pub(crate) errors_by_pid: HashMap<ProcessId, ReadError>,
    /// Applications `AXWindows` returned empty for while the WindowServer
    /// inventory still lists a real window. Sorted by PID.
    pub(crate) enumeration_gaps: Vec<WindowEnumerationGap>,
    pub(crate) hidden_by_pid: HashMap<ProcessId, bool>,
    /// Per-pid application facts read in this generation. `Err` means the read
    /// could not establish the fact; `Ok(None)` is the application's definite
    /// answer that it has no bundle identifier. Multi-display window ownership
    /// and window rules share this one cache and generation instead of opening
    /// a second `NSRunningApplication` path (ADR-0032: unreadable != absent).
    pub(crate) bundle_ids_by_pid: HashMap<ProcessId, Result<Option<String>, ReadError>>,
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
            facts_read_seq: HashMap::new(),
            facts_age_by_window: HashMap::new(),
            errors_by_window: HashMap::new(),
            errors_by_pid: HashMap::new(),
            enumeration_gaps: Vec::new(),
            hidden_by_pid: HashMap::new(),
            bundle_ids_by_pid: HashMap::new(),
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
    inventory_invalidation_epoch: u64,
}

/// How much of a published generation one fact change can contradict.
///
/// The scope is what lets a generation survive the events that arrive while it
/// runs. A window that moved says nothing about the other windows, so only its
/// own facts have to be retired; a Space or display change re-scopes
/// `AXWindows` itself, so the whole inventory has to be read again (ADR-0034).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvalidationScope {
    /// The window set or the enumeration scope itself may have changed: an
    /// application launched, terminated, or changed Space, or a display did.
    Inventory,
    /// One application's facts changed (hidden state, window set).
    Application(ProcessId),
    /// One window's facts changed (moved, resized, minimized, restored).
    Window(WindowId),
}

impl InvalidationScope {
    const fn changes_inventory(self) -> bool {
        matches!(self, Self::Inventory)
    }
}

/// How long an application whose Accessibility read timed out is left alone.
///
/// A single unresponsive process otherwise costs one full messaging timeout in
/// every generation. Real-machine measurement on 2026-11-25: one system XPC
/// service that never answers `AXHidden` or `AXWindows` made every generation
/// take 1.1 s while the other 48 applications together took ~35 ms.
const UNRESPONSIVE_BASE_COOLDOWN: Duration = Duration::from_secs(1);
const UNRESPONSIVE_MAX_COOLDOWN: Duration = Duration::from_secs(60);

/// A timed-out read only counts as "unresponsive" when it actually waited.
///
/// Accessibility reports `kAXErrorCannotComplete` almost immediately for some
/// processes; those are retried every generation as before. The cooldown is
/// for the read that consumes a real share of the 500 ms messaging timeout.
const UNRESPONSIVE_SLOW_READ: Duration = Duration::from_millis(250);

/// Slow `AXWindows` timeouts in a row before an application is left alone.
///
/// One missed read is not evidence of an unresponsive process: an application
/// that is busy minimizing or launching can miss a single round trip and then
/// answer normally. The cooldown starts only when the *next* attempt times out
/// as well, which is what a process that never answers does.
const UNRESPONSIVE_TIMEOUT_STREAK: u32 = 2;

/// Cooldown after `consecutive_timeouts` failed reads, doubling to a bound.
///
/// The first cooldown is short on purpose: an application that is busy for two
/// reads and then answers again must not lose five seconds of freshness. A
/// process that keeps missing doubles to one probe per minute, so the cost of a
/// permanently unresponsive one stays negligible. Recovery is immediate on the
/// first successful read.
fn unresponsive_cooldown(consecutive_timeouts: u32) -> Duration {
    let doublings = consecutive_timeouts.saturating_sub(1).min(6);
    (UNRESPONSIVE_BASE_COOLDOWN * (1 << doublings)).min(UNRESPONSIVE_MAX_COOLDOWN)
}

#[derive(Debug, Clone, Copy)]
struct ResponsivenessEntry {
    consecutive_timeouts: u32,
    probe_after: Instant,
}

/// Applications whose Accessibility reads timed out recently.
///
/// This is not a cache of facts: it only decides when the next *attempt* is
/// worth its messaging timeout. A skipped application keeps its retained facts
/// and is reported as an enumeration gap, so a reader still learns that its
/// facts are old (ADR-0032's "a failed read is a missing fact").
#[derive(Debug, Default)]
struct ApplicationResponsiveness {
    entries: HashMap<ProcessId, ResponsivenessEntry>,
}

impl ApplicationResponsiveness {
    fn may_read(&self, pid: ProcessId, now: Instant) -> bool {
        self.entries
            .get(&pid)
            .is_none_or(|entry| entry.probe_after <= now)
    }

    fn record_timeout(&mut self, pid: ProcessId, now: Instant) {
        let entry = self.entries.entry(pid).or_insert(ResponsivenessEntry {
            consecutive_timeouts: 0,
            probe_after: now,
        });
        entry.consecutive_timeouts = entry.consecutive_timeouts.saturating_add(1);
        if entry.consecutive_timeouts >= UNRESPONSIVE_TIMEOUT_STREAK {
            // The first strike only makes the next attempt happen now.
            entry.probe_after = now
                + unresponsive_cooldown(
                    entry.consecutive_timeouts - UNRESPONSIVE_TIMEOUT_STREAK + 1,
                );
        }
    }

    fn record_success(&mut self, pid: ProcessId) {
        self.entries.remove(&pid);
    }

    /// Forget applications that left the session so the map cannot grow.
    fn retain(&mut self, pids: &HashSet<ProcessId>) {
        self.entries.retain(|pid, _| pids.contains(pid));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecentWindowFact {
    pub(crate) frame: Option<spool_domain::Rect>,
    pub(crate) is_full_screen: bool,
    pub(crate) snapshot: RecentWindowSnapshot,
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

            let snapshot = capture(&|| self.current_invalidation_seq(), &mut responsiveness)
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

fn capture(
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
) -> Result<WindowSnapshot, ReadError> {
    if !accessibility::accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let windows = cg::enumerate_all()?;
    let own_pid = ProcessId(std::process::id() as i32);
    let real_window_counts = real_window_counts(&windows, own_pid);
    let on_screen_window_counts = on_screen_window_counts(&windows, own_pid);
    let mut pids = windows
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

    for pid in pids.drain() {
        // Taken before the first read so any invalidation that lands while
        // this application is being read retires its facts at publish.
        let read_seq = current_invalidation_seq();
        let real_windows = real_window_counts.get(&pid).copied().unwrap_or(0);
        let on_screen_windows = on_screen_window_counts.get(&pid).copied().unwrap_or(0);
        let appkit_hidden = super::appkit::app_is_hidden(pid.0);
        // One AppKit read per pid per generation. This is the shared per-pid
        // application fact cache; rules and multi-display ownership both read
        // it through the `WindowReading` port (no second read path).
        bundle_ids_by_pid.insert(
            pid,
            super::appkit::bundle_identifier(pid.0).map_err(ReadError::Platform),
        );

        // An application with no Normal-layer window of real extent anywhere
        // in the session has no layout-writable window, so per-window facts
        // cannot matter. This is a structural property of the session-wide
        // inventory (ADR-0034 §1), not the display-scoped on-screen flag the
        // disabled prefilter below depends on: menu-bar agents, status-item
        // owners and shadow-only helpers hit it, and each otherwise costs an
        // `AXWindows` round trip in every generation (21 of 49 applications on
        // the 2026-11-25 measurement host). `CursorUIViewService` does *not*
        // hit it — the inventory reports real windows for it — so it relies on
        // the unresponsive backoff below.
        if real_windows == 0 {
            hidden_by_pid.insert(pid, appkit_hidden);
            continue;
        }

        if !responsiveness.may_read(pid, Instant::now()) {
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
        // A slow `AXHidden` is not enough to call the application unresponsive:
        // it is one attribute, and an application that is busy minimizing may
        // miss it while still enumerating its windows fine. The AppKit value is
        // the fallback the old code OR-ed in anyway.
        hidden_by_pid.insert(
            pid,
            appkit_hidden || accessibility::application_is_hidden(pid).unwrap_or(false),
        );
        if skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, on_screen_windows) {
            // The read would be structurally empty. These windows are on
            // another Space (or off-screen), so they are not layout-writable
            // and their facts stay retained either way.
            if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, 0) {
                enumeration_gaps.push(gap);
            }
            continue;
        }
        let ax_start = Instant::now();
        let elements = match accessibility::window_elements(pid) {
            Ok(elements) => {
                responsiveness.record_success(pid);
                elements
            }
            Err(error) => {
                let ax_elapsed = ax_start.elapsed();
                // `AXWindows` is the read that produces the facts. Only a read
                // that actually sat on the messaging timeout makes the
                // application unresponsive; `kAXErrorCannotComplete` comes back
                // in well under a millisecond and stays on the normal retry
                // path.
                if matches!(error, ReadError::Timeout(_)) && ax_elapsed >= UNRESPONSIVE_SLOW_READ {
                    responsiveness.record_timeout(pid, Instant::now());
                }
                errors_by_pid.insert(pid, error);
                continue;
            }
        };
        if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, elements.len()) {
            enumeration_gaps.push(gap);
        }
        for element in elements {
            let fact_result = accessibility::window_id_of(&element).and_then(|window_id| {
                let Some(window_id) = window_id else {
                    return Ok(None);
                };
                accessibility::read_facts(&element).map(|facts| Some((window_id, facts)))
            });
            match fact_result {
                Ok(Some((window_id, facts))) => {
                    facts_by_window.insert(window_id, facts);
                    facts_read_seq.insert(window_id, read_seq);
                }
                Ok(None) => {}
                Err(error) => {
                    let window_id = accessibility::window_id_of(&element).ok().flatten();
                    if let Some(window_id) = window_id {
                        errors_by_window.insert(window_id, error);
                    }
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
        facts_read_seq,
        facts_age_by_window: HashMap::new(),
        errors_by_window,
        errors_by_pid,
        enumeration_gaps,
        hidden_by_pid,
        bundle_ids_by_pid,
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
        EnumerationGapReason, FocusedWindowSnapshot, RecentFocusedWindow, RecentWindowFact,
        SnapshotCacheState, WindowEnumerationGap, WindowSnapshot, enumeration_gap,
        focused_snapshot, on_screen_window_counts, real_window_counts, skips_ax_enumeration,
    };
    use spool_domain::{
        ProcessId, ReadError, RecentWindowSnapshot, Window, WindowFactAge, WindowId,
    };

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
            facts_read_seq: Default::default(),
            facts_age_by_window: Default::default(),
            errors_by_window: Default::default(),
            errors_by_pid: Default::default(),
            enumeration_gaps: Vec::new(),
            hidden_by_pid: Default::default(),
            bundle_ids_by_pid: Default::default(),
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
        state.invalidate(super::InvalidationScope::Inventory);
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
                    facts_age: WindowFactAge::Current {
                        generation: request.id,
                    },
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
                    facts_age: WindowFactAge::Current {
                        generation: second.id,
                    },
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

    fn inventory_window(window_id: WindowId, pid: ProcessId, is_on_screen: bool) -> Window {
        Window {
            id: window_id,
            pid,
            app_name: Some("Terminal".into()),
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen,
            snapshot: None,
            cg_bounds: None,
        }
    }

    /// One generation whose inventory contains exactly these windows; only the
    /// windows in `enumerated` also carry facts, like a Space-scoped
    /// `AXWindows` read.
    fn generation_snapshot(
        windows: Vec<Window>,
        enumerated: &[(WindowId, spool_domain::Rect)],
        hidden: &[ProcessId],
    ) -> WindowSnapshot {
        let mut snapshot = snapshot();
        snapshot.windows_by_id = windows
            .iter()
            .cloned()
            .map(|window| (window.id, window))
            .collect();
        snapshot.windows = windows;
        for (window_id, frame) in enumerated {
            snapshot.facts_by_window.insert(
                *window_id,
                crate::accessibility::AXWindowFacts {
                    title: Some(format!("title {}", window_id.0)),
                    frame: Some(*frame),
                    is_minimized: true,
                    ..Default::default()
                },
            );
            // Read before any invalidation: the first invalidation this test
            // raises supersedes it.
            snapshot.facts_read_seq.insert(*window_id, 0);
        }
        snapshot.hidden_by_pid = hidden.iter().map(|pid| (*pid, true)).collect();
        snapshot
    }

    /// Publish one generation the way the worker loop does: prepare, take the
    /// request, publish, consume.
    fn publish_generation(
        state: &mut SnapshotCacheState,
        snapshot: WindowSnapshot,
    ) -> super::RefreshRequest {
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot));
        state.consume();
        request
    }

    /// ADR-0034: a window this generation did not enumerate keeps its
    /// Accessibility facts but every inventory/AppKit field is refreshed, so
    /// `dump` can no longer report a window on another Space as on-screen.
    #[test]
    fn a_retained_fact_refreshes_on_screen_and_hidden_from_the_current_generation() {
        let mut state = SnapshotCacheState::default();
        let rect = spool_domain::Rect::new(10.0, 20.0, 300.0, 400.0);
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), rect)],
                &[],
            ),
        );
        let fact = state.recent_window_fact(WindowId(7)).expect("current fact");
        assert_eq!(
            fact.snapshot.facts_age,
            WindowFactAge::Current {
                generation: first.id
            }
        );
        assert!(fact.snapshot.is_on_screen);
        assert!(!fact.snapshot.is_hidden);

        let second = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), false)],
                &[],
                &[ProcessId(1)],
            ),
        );
        assert!(second.id > first.id);
        let fact = state
            .recent_window_fact(WindowId(7))
            .expect("retained fact");
        assert_eq!(
            fact.snapshot.facts_age,
            WindowFactAge::Retained {
                generation: first.id
            },
            "the generation that actually read the AX facts is the one reported"
        );
        assert!(
            !fact.snapshot.is_on_screen,
            "on-screen must follow this generation's inventory, never the retained read"
        );
        assert!(
            fact.snapshot.is_hidden,
            "hidden is an AppKit fact refreshed every generation"
        );
        assert_eq!(fact.snapshot.title.as_deref(), Some("title 7"));
        assert_eq!(fact.snapshot.frame, Some(rect));
    }

    /// Only a successful inventory read may delete a retained fact.
    #[test]
    fn a_window_absent_from_a_successful_inventory_is_pruned() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(&mut state, generation_snapshot(Vec::new(), &[], &[]));
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            None,
            "a window the WindowServer no longer lists anywhere must not keep its facts"
        );
        assert!(!state.retained_window_facts.contains_key(&WindowId(7)));
    }

    /// A failed generation is a missing read, not an empty world.
    #[test]
    fn a_failed_generation_neither_prunes_nor_ages_the_ledger() {
        let mut state = SnapshotCacheState::default();
        let rect = spool_domain::Rect::new(0.0, 0.0, 40.0, 50.0);
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), rect)],
                &[],
            ),
        );

        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            WindowSnapshot::failed(ReadError::AccessibilityDenied)
        ));
        state.consume();
        assert!(
            state.recent_window_fact(WindowId(7)).is_some(),
            "losing Accessibility must not erase facts the user could still be looking at"
        );

        let recovered = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[],
                &[],
            ),
        );
        assert!(recovered.id > request.id);
        assert_eq!(
            state
                .recent_window_fact(WindowId(7))
                .expect("retained fact")
                .snapshot
                .facts_age,
            WindowFactAge::Retained {
                generation: first.id
            },
            "the first recovered generation still reports the old read generation"
        );
    }

    /// A WindowID the system reused belongs to a different window; inheriting
    /// the previous title/frame would describe a window that no longer exists.
    #[test]
    fn a_reused_window_id_does_not_inherit_retained_facts() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(2), true)],
                &[],
                &[],
            ),
        );
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            None,
            "the same id under a new owner is a different window"
        );
    }

    /// Retained facts are diagnostic only: the snapshot's current-fact map must
    /// not grow an entry, because `live_window`/layout read exactly that map.
    #[test]
    fn retained_facts_never_enter_the_current_fact_map() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[],
                &[],
            ),
        );

        let snapshot = state.current().expect("published snapshot");
        assert!(
            !snapshot.facts_by_window.contains_key(&WindowId(7)),
            "a retained fact is not a current fact"
        );
        assert_eq!(
            snapshot.facts_age_by_window.get(&WindowId(7)),
            Some(&WindowFactAge::Retained { generation: 1 }),
            "the age map names the generation that read it"
        );
        assert!(state.recent_window_fact(WindowId(7)).is_some());
    }

    /// An older generation whose publish is rejected must not advance ages or
    /// prune: the newer invalidation already owns the ledger.
    #[test]
    fn a_rejected_older_generation_leaves_the_ledger_untouched() {
        let mut state = SnapshotCacheState::default();
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        let before = state.recent_window_fact(WindowId(7));

        // A refresh captured before the invalidation finishes afterwards with
        // an empty inventory; it must be discarded, not prune the window.
        assert!(state.prepare().is_none());
        let stale = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Inventory);
        assert!(!state.publish(stale, generation_snapshot(Vec::new(), &[], &[])));

        assert_eq!(state.recent_window_fact(WindowId(7)), before);
        assert_eq!(
            state
                .retained_window_facts
                .get(&WindowId(7))
                .map(|f| f.read_generation),
            Some(first.id)
        );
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
        state.invalidate(super::InvalidationScope::Inventory);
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

        state.invalidate(super::InvalidationScope::Inventory);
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

    /// An *inventory* change still refuses the in-flight pass: its window list
    /// may no longer describe the system.
    #[test]
    fn invalidation_during_capture_discards_the_result_and_refreshes_again() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Inventory);

        assert!(!state.publish(request, snapshot()));
        state.abandon_stale_refresh();
        let refresh = state.next_refresh().expect("new refresh is in flight");
        assert_eq!(refresh.invalidation_epoch, 1);
        assert!(state.publish(refresh, snapshot()));
        assert!(state.current().is_ok());
    }

    fn two_window_generation() -> WindowSnapshot {
        generation_snapshot(
            vec![
                inventory_window(WindowId(7), ProcessId(1), true),
                inventory_window(WindowId(8), ProcessId(2), true),
            ],
            &[
                (WindowId(7), spool_domain::Rect::new(0.0, 0.0, 100.0, 100.0)),
                (
                    WindowId(8),
                    spool_domain::Rect::new(200.0, 0.0, 100.0, 100.0),
                ),
            ],
            &[],
        )
    }

    /// A window that moved while the pass ran says nothing about the other
    /// windows: the pass publishes and only that window's read is retired, so
    /// it keeps its previous retained fact instead of reaching layout as a
    /// current one (ADR-0034).
    #[test]
    fn a_window_invalidation_during_capture_publishes_and_retires_only_that_window() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));

        assert!(
            state.publish(request, two_window_generation()),
            "a fact-scoped change must not throw away the whole generation"
        );
        let published = state.snapshot.clone().expect("published");
        assert!(
            !published.facts_by_window.contains_key(&WindowId(7)),
            "the window that changed is no longer a current fact"
        );
        assert!(
            published.facts_by_window.contains_key(&WindowId(8)),
            "an untouched window keeps its current fact"
        );
        assert!(state.current().is_ok());
    }

    /// The published generation stays readable: the retired window is missing
    /// a *current* fact, not the whole inventory.
    /// The generation that retires a fact must schedule the one that reads it
    /// again; a command reader never calls `prepare` and would otherwise keep
    /// the retired fact forever on a quiet desktop.
    #[test]
    fn a_generation_that_retires_a_fact_schedules_the_next_read() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));

        assert!(state.publish(request, two_window_generation()));
        assert!(
            state.next_refresh().is_some(),
            "the retired window still needs a current fact"
        );
    }

    #[test]
    fn a_window_invalidation_does_not_make_the_published_generation_unreadable() {
        let mut state = SnapshotCacheState::default();
        let first = publish_generation(&mut state, two_window_generation());
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));
        let current = state
            .current()
            .expect("a window-scoped change does not invalidate the inventory");
        assert_eq!(current.request_id, first.id);
    }

    #[test]
    fn an_application_invalidation_retires_only_that_applications_windows() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Application(ProcessId(1)));

        assert!(state.publish(request, two_window_generation()));
        let published = state.snapshot.clone().expect("published");
        assert!(!published.facts_by_window.contains_key(&WindowId(7)));
        assert!(published.facts_by_window.contains_key(&WindowId(8)));
    }

    /// A fact read *after* the change is newer than it, so it stays current:
    /// only reads that started before the change are retired.
    #[test]
    fn a_fact_read_after_the_invalidation_stays_current() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));
        let mut snapshot = two_window_generation();
        snapshot.facts_read_seq.insert(WindowId(7), 1);

        assert!(state.publish(request, snapshot));
        let published = state.snapshot.clone().expect("published");
        assert!(published.facts_by_window.contains_key(&WindowId(7)));
    }

    /// The reported failure: a change storm arriving faster than one capture
    /// used to make every generation stale, so nothing was ever published.
    /// Scoped changes now retire the affected window and let each pass through.
    #[test]
    fn a_scoped_invalidation_storm_still_publishes_every_generation() {
        let mut state = SnapshotCacheState::default();
        for _ in 0..20 {
            assert!(state.prepare().is_none());
            let request = state.next_refresh().expect("refresh is in flight");
            // An event lands while the pass is running.
            state.invalidate(super::InvalidationScope::Window(WindowId(7)));
            assert!(
                state.publish(request, two_window_generation()),
                "each pass publishes instead of being discarded"
            );
            state.consume();
        }
        assert!(state.current().is_ok());
    }

    #[test]
    fn unresponsive_cooldown_doubles_to_a_bound() {
        use super::{UNRESPONSIVE_MAX_COOLDOWN, unresponsive_cooldown};
        assert_eq!(unresponsive_cooldown(1), std::time::Duration::from_secs(1));
        assert_eq!(unresponsive_cooldown(2), std::time::Duration::from_secs(2));
        assert_eq!(unresponsive_cooldown(3), std::time::Duration::from_secs(4));
        assert_eq!(unresponsive_cooldown(4), std::time::Duration::from_secs(8));
        assert_eq!(unresponsive_cooldown(5), std::time::Duration::from_secs(16));
        assert_eq!(unresponsive_cooldown(6), std::time::Duration::from_secs(32));
        assert_eq!(unresponsive_cooldown(7), UNRESPONSIVE_MAX_COOLDOWN);
        assert_eq!(unresponsive_cooldown(9), UNRESPONSIVE_MAX_COOLDOWN);
    }

    /// One missed read is transient: the next attempt still happens. Only a
    /// process that misses again is left alone, and a success forgets it
    /// immediately.
    #[test]
    fn a_single_timeout_does_not_start_a_cooldown_but_a_streak_does() {
        use super::ApplicationResponsiveness;
        let mut responsiveness = ApplicationResponsiveness::default();
        let now = std::time::Instant::now();
        assert!(responsiveness.may_read(ProcessId(1), now));
        responsiveness.record_timeout(ProcessId(1), now);
        assert!(
            responsiveness.may_read(ProcessId(1), now),
            "a busy application is retried on the next generation"
        );
        responsiveness.record_timeout(ProcessId(1), now);
        assert!(
            !responsiveness.may_read(ProcessId(1), now),
            "a second consecutive timeout starts the cooldown"
        );
        let after_cooldown = now + std::time::Duration::from_secs(2);
        assert!(responsiveness.may_read(ProcessId(1), after_cooldown));
        responsiveness.record_timeout(ProcessId(1), after_cooldown);
        assert!(
            !responsiveness.may_read(ProcessId(1), after_cooldown),
            "a third timeout backs off further"
        );
        assert!(responsiveness.may_read(
            ProcessId(1),
            after_cooldown + std::time::Duration::from_secs(3)
        ));
        responsiveness.record_success(ProcessId(1));
        assert!(responsiveness.may_read(ProcessId(1), now));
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
        cache.invalidate(super::InvalidationScope::Inventory);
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
        let mut on_screen = cg_window(
            1,
            7,
            spool_domain::WindowLayer::Normal,
            spool_domain::Rect::new(0.0, 0.0, 900.0, 600.0),
        );
        on_screen.is_on_screen = true;
        let windows = [
            on_screen,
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

        let on_screen = on_screen_window_counts(&windows, ProcessId(999));
        assert_eq!(on_screen.get(&ProcessId(7)), Some(&1));
        assert!(
            !on_screen.contains_key(&ProcessId(8)),
            "a helper strip is never an on-screen real window"
        );

        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 1, 0),
            Some(WindowEnumerationGap {
                pid: ProcessId(7),
                real_windows: 1,
                on_screen_windows: 1,
                enumerated_windows: 0,
                reason: EnumerationGapReason::EmptyOnScreenEnumeration,
            }),
            "an empty AXWindows over an on-screen window is a gap, not a windowless application"
        );
        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 1, 1),
            None,
            "enumerating every on-screen window proves the application was enumerated"
        );
        assert_eq!(
            enumeration_gap(ProcessId(8), 0, 0, 0),
            None,
            "an application the WindowServer gives no real window is genuinely windowless"
        );
    }

    #[test]
    fn gap_reasons_distinguish_off_screen_from_not_yet_enumerated() {
        assert_eq!(
            enumeration_gap(ProcessId(3), 2, 0, 0).map(|gap| gap.reason),
            Some(EnumerationGapReason::NoOnScreenWindow),
            "real windows but none on-screen means another Space (or minimized/hidden)"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 2, 2, 0).map(|gap| gap.reason),
            Some(EnumerationGapReason::EmptyOnScreenEnumeration),
            "on-screen windows the enumeration has not caught up with are a different gap"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 3, 3, 1).map(|gap| gap.reason),
            Some(EnumerationGapReason::PartialEnumeration),
            "fewer enumerated than on-screen is a partial enumeration signal"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 3, 1, 1),
            None,
            "enumerating every on-screen window is not a gap even when the application owns more"
        );
    }

    #[test]
    fn offscreen_prefilter_is_disabled_until_real_machine_evidence() {
        assert!(
            !skips_ax_enumeration(super::SKIP_OFFSCREEN_AX_ENUMERATION, 0),
            "the prefilter stays off until a real-machine comparison confirms kCGWindowIsOnscreen"
        );
        assert!(
            !skips_ax_enumeration(super::SKIP_OFFSCREEN_AX_ENUMERATION, 2),
            "an application with on-screen windows is always read"
        );
        assert!(
            skips_ax_enumeration(true, 0),
            "when enabled, a pid without on-screen windows is skipped"
        );
        assert!(
            !skips_ax_enumeration(true, 1),
            "when enabled, one on-screen window still needs the AX read"
        );
    }
}
