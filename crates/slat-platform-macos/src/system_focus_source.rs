//! The one debounced reader of the system focus fact.
//!
//! `AXFocusedWindowChanged` arrives on the Accessibility worker's thread and
//! `NSWorkspaceDidActivateApplicationNotification` on the AppKit main thread;
//! a single `Cmd+Tab` or an App-internal window switch can fire both, often
//! several times within a few milliseconds. Reading the focus fact once per
//! callback would emit a burst of `SystemEvent::FocusChanged` values whose
//! intermediate ids are already stale.
//!
//! [`FocusChangeSignal`] is the `Send` handle both sources call. It only sets
//! a pending flag and wakes the single tick scheduler; the debounce deadline
//! is anchored by the implementation tick hub on the next `Platform::advance`,
//! and the drain reads whatever the system focus fact names when it runs, so
//! the last focus wins by construction. The callback is an `Rc` confined to
//! the AppKit main thread, which is why the drain itself is a plain function
//! keyed by an id (the same shape the window observer's frontend registry
//! uses).

use crate::legacy::{FOCUS_CHANGE_DEBOUNCE, SystemEvent};
use crate::tick::{MacosTickHub, TickTarget};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

type FocusEventCallback = Rc<RefCell<Option<Box<dyn FnMut(SystemEvent)>>>>;
type WakeSignal = Arc<dyn Fn() + Send + Sync>;

static NEXT_FOCUS_SOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// The main-thread half of one focus source: the shared event callback and the
/// "a drain is owed" flag.
struct FocusSource {
    on_event: FocusEventCallback,
    pending: Arc<AtomicBool>,
}

thread_local! {
    /// Focus drains live on the AppKit main thread; the notification that
    /// schedules a drain arrives from the Accessibility worker thread, so a
    /// `Send` closure may only carry the id.
    static FOCUS_SOURCES: RefCell<BTreeMap<u64, Rc<FocusSource>>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// A cloneable, `Send` handle that asks the main thread to read the system
/// focus fact after [`FOCUS_CHANGE_DEBOUNCE`].
///
/// The handle carries no payload on purpose: a burst of callbacks coalesces
/// into one read, and the read names whatever window the system focus fact
/// points at when the debounce expires — never a window id captured before
/// the user finished switching.
#[derive(Clone)]
pub struct FocusChangeSignal {
    source_id: u64,
    pending: Arc<AtomicBool>,
    wake: Option<WakeSignal>,
}

impl FocusChangeSignal {
    /// Ask for one coalesced focus read. Callable from any thread; the wake
    /// signal only tells the single tick scheduler to run a tick, and the
    /// debounce itself is anchored by `Platform::advance(now)`.
    pub fn notify(&self) {
        if !self.pending.swap(true, Ordering::SeqCst)
            && let Some(wake) = &self.wake
        {
            wake();
        }
    }
}

/// The pure debounce state machine: a pending notification is anchored to a
/// deadline on the first tick that sees it and drained once that deadline is
/// reached. Repeated notifications inside the window coalesce into the one
/// drain; a notification arriving after the drain clears the flag schedules a
/// fresh deadline.
#[derive(Debug, Default)]
struct FocusDebounce {
    pending: Arc<AtomicBool>,
    last_now: Option<Instant>,
    deadline: Option<Instant>,
}

impl FocusDebounce {
    fn new(pending: Arc<AtomicBool>) -> Self {
        Self {
            pending,
            last_now: None,
            deadline: None,
        }
    }

    /// Advance to `now`; returns `true` when the debounced drain is due.
    fn poll(&mut self, now: Instant) -> bool {
        self.last_now = Some(now);
        if !self.pending.load(Ordering::SeqCst) {
            self.deadline = None;
            return false;
        }
        let deadline = *self.deadline.get_or_insert(now + FOCUS_CHANGE_DEBOUNCE);
        if now < deadline {
            return false;
        }
        self.deadline = None;
        // Clear before the drain runs: a notification that arrives while the
        // read is in flight must set the flag again and schedule its own drain
        // instead of being swallowed by the one that is already running.
        self.pending.store(false, Ordering::SeqCst);
        true
    }

    fn next_deadline(&self) -> Option<Instant> {
        if !self.pending.load(Ordering::SeqCst) {
            return None;
        }
        self.deadline.or(self.last_now)
    }
}

struct FocusDebounceTarget {
    source_id: u64,
    debounce: FocusDebounce,
}

impl TickTarget for FocusDebounceTarget {
    fn advance(&mut self, now: Instant) {
        if self.debounce.poll(now) {
            drain_focus_source(self.source_id);
        }
    }

    fn next_deadline(&self, _frame: std::time::Duration) -> Option<Instant> {
        self.debounce.next_deadline()
    }
}

/// The owning half: register a focus drain for one event callback.
///
/// Dropping it removes the registration, so a freed daemon cannot leave a
/// queued drain pointing at a stale callback.
pub(crate) struct FocusChangeSource {
    source_id: u64,
    pending: Arc<AtomicBool>,
    wake: Option<WakeSignal>,
}

impl FocusChangeSource {
    /// Must be called on the AppKit main thread: the drain invokes a
    /// main-thread-only callback.
    pub(crate) fn new(on_event: FocusEventCallback) -> Self {
        Self::with_tick(on_event, None, None)
    }

    pub(crate) fn with_tick(
        on_event: FocusEventCallback,
        hub: Option<&MacosTickHub>,
        wake: Option<WakeSignal>,
    ) -> Self {
        let source_id = NEXT_FOCUS_SOURCE_ID.fetch_add(1, Ordering::Relaxed);
        let pending = Arc::new(AtomicBool::new(false));
        FOCUS_SOURCES.with(|sources| {
            sources.borrow_mut().insert(
                source_id,
                Rc::new(FocusSource {
                    on_event,
                    pending: Arc::clone(&pending),
                }),
            );
        });
        if let Some(hub) = hub {
            hub.register(Rc::new(RefCell::new(FocusDebounceTarget {
                source_id,
                debounce: FocusDebounce::new(Arc::clone(&pending)),
            })));
        }
        Self {
            source_id,
            pending,
            wake,
        }
    }

    pub(crate) fn signal(&self) -> FocusChangeSignal {
        FocusChangeSignal {
            source_id: self.source_id,
            pending: Arc::clone(&self.pending),
            wake: self.wake.clone(),
        }
    }
}

impl Drop for FocusChangeSource {
    fn drop(&mut self) {
        FOCUS_SOURCES.with(|sources| {
            sources.borrow_mut().remove(&self.source_id);
        });
    }
}

/// Read the system focus fact once and emit one `FocusChanged`.
///
/// `None` covers both "no window owns focus" and an unreadable fact: the ring
/// has nothing to draw either way, and the engine keeps its own focus truth
/// (ticket 04 owns that judgement).
fn drain_focus_source(source_id: u64) {
    let source = FOCUS_SOURCES.with(|sources| sources.borrow().get(&source_id).cloned());
    let Some(source) = source else {
        return;
    };
    // The same cheap event-time read the engine uses after an application
    // activation: identity only, no snapshot generation. An unreadable or
    // empty fact is reported as `None`, per the port's contract.
    let focused = crate::accessibility::focused_live_window()
        .ok()
        .flatten()
        .map(|live| live.window.id);
    let mut callback = source.on_event.borrow_mut();
    if let Some(callback) = callback.as_mut() {
        callback(SystemEvent::FocusChanged(focused));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy::WindowId;

    #[test]
    fn one_pending_drain_covers_a_burst_of_notifications() {
        let pending = Arc::new(AtomicBool::new(false));
        let mut debounce = FocusDebounce::new(Arc::clone(&pending));
        let start = Instant::now();

        pending.store(true, Ordering::SeqCst);
        assert!(!debounce.poll(start), "the first tick anchors the window");
        assert_eq!(
            debounce.next_deadline(),
            Some(start + FOCUS_CHANGE_DEBOUNCE)
        );
        // More notifications inside the window coalesce into the same drain.
        pending.store(true, Ordering::SeqCst);
        assert!(!debounce.poll(start + FOCUS_CHANGE_DEBOUNCE / 2));
        assert!(debounce.poll(start + FOCUS_CHANGE_DEBOUNCE));
        assert!(
            !pending.load(Ordering::SeqCst),
            "the drain cleared the flag"
        );
        assert_eq!(debounce.next_deadline(), None);

        // A notification arriving after the drain schedules a fresh window.
        pending.store(true, Ordering::SeqCst);
        let later = start + FOCUS_CHANGE_DEBOUNCE * 3;
        assert!(!debounce.poll(later));
        assert!(debounce.poll(later + FOCUS_CHANGE_DEBOUNCE));
    }

    #[test]
    fn a_notification_during_the_drain_is_not_swallowed() {
        let pending = Arc::new(AtomicBool::new(false));
        let mut debounce = FocusDebounce::new(Arc::clone(&pending));
        let start = Instant::now();
        pending.store(true, Ordering::SeqCst);
        assert!(!debounce.poll(start));
        assert!(debounce.poll(start + FOCUS_CHANGE_DEBOUNCE));
        // The read is in flight and a new notification arrives: the flag goes
        // true again and the next tick anchors a new deadline.
        pending.store(true, Ordering::SeqCst);
        let next = start + FOCUS_CHANGE_DEBOUNCE * 2;
        assert!(!debounce.poll(next));
        assert!(debounce.poll(next + FOCUS_CHANGE_DEBOUNCE));
    }

    #[test]
    fn a_signal_is_send_and_clonable() {
        fn assert_send<T: Send + Clone>() {}
        assert_send::<FocusChangeSignal>();
    }

    #[test]
    fn a_window_id_is_what_the_event_carries() {
        let event = SystemEvent::FocusChanged(Some(WindowId(4)));
        assert!(matches!(
            event,
            SystemEvent::FocusChanged(Some(WindowId(4)))
        ));
    }
}
