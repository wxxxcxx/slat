//! The one debounced reader of the system focus fact.
//!
//! `AXFocusedWindowChanged` arrives on the Accessibility worker's thread and
//! `NSWorkspaceDidActivateApplicationNotification` on the AppKit main thread;
//! a single `Cmd+Tab` or an App-internal window switch can fire both, often
//! several times within a few milliseconds. Reading the focus fact once per
//! callback would emit a burst of `SystemEvent::FocusChanged` values whose
//! intermediate ids are already stale.
//!
//! [`FocusChangeSignal`] is the `Send` handle both sources call. It coalesces
//! requests: at most one drain is scheduled at a time, and the scheduled drain
//! reads whatever the system focus fact names when it runs, so the last focus
//! wins by construction. The callback is an `Rc` confined to the AppKit main
//! thread, which is why the drain itself is a plain function keyed by an id
//! (the same shape the window observer's frontend registry uses).

use crate::legacy::{FOCUS_CHANGE_DEBOUNCE, SystemEvent};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

type FocusEventCallback = Rc<RefCell<Option<Box<dyn FnMut(SystemEvent)>>>>;

static NEXT_FOCUS_SOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// The main-thread half of one focus source: the shared event callback and the
/// "one drain already queued" flag.
struct FocusSource {
    on_event: FocusEventCallback,
    scheduled: Arc<AtomicBool>,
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
    scheduled: Arc<AtomicBool>,
}

impl FocusChangeSignal {
    /// Ask for one coalesced focus read. Callable from any thread; the work
    /// runs on the AppKit main queue.
    pub fn notify(&self) {
        if !should_schedule(&self.scheduled) {
            return;
        }
        let source_id = self.source_id;
        crate::dispatch_after_to_main(FOCUS_CHANGE_DEBOUNCE, move || drain_focus_source(source_id));
    }
}

/// Claim the one pending drain slot. `true` means this caller must schedule the
/// drain; every concurrent caller is already covered by the one in flight.
fn should_schedule(scheduled: &AtomicBool) -> bool {
    !scheduled.swap(true, Ordering::SeqCst)
}

/// The owning half: register a focus drain for one event callback.
///
/// Dropping it removes the registration, so a freed daemon cannot leave a
/// queued drain pointing at a stale callback.
pub(crate) struct FocusChangeSource {
    source_id: u64,
    scheduled: Arc<AtomicBool>,
}

impl FocusChangeSource {
    /// Must be called on the AppKit main thread: the drain invokes a
    /// main-thread-only callback.
    pub(crate) fn new(on_event: FocusEventCallback) -> Self {
        let source_id = NEXT_FOCUS_SOURCE_ID.fetch_add(1, Ordering::Relaxed);
        let scheduled = Arc::new(AtomicBool::new(false));
        FOCUS_SOURCES.with(|sources| {
            sources.borrow_mut().insert(
                source_id,
                Rc::new(FocusSource {
                    on_event,
                    scheduled: Arc::clone(&scheduled),
                }),
            );
        });
        Self {
            source_id,
            scheduled,
        }
    }

    pub(crate) fn signal(&self) -> FocusChangeSignal {
        FocusChangeSignal {
            source_id: self.source_id,
            scheduled: Arc::clone(&self.scheduled),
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
    // Release the slot before reading: a focus notification that arrives
    // while the Accessibility read is in flight must schedule its own drain
    // instead of being swallowed by the one that is already running. That
    // extra read is bounded (one queued drain) and is what makes "the last
    // callback wins" true even for a burst that straddles the read.
    source.scheduled.store(false, Ordering::SeqCst);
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
        let scheduled = AtomicBool::new(false);
        assert!(
            should_schedule(&scheduled),
            "the first notification schedules"
        );
        assert!(
            !should_schedule(&scheduled),
            "every notification inside the debounce window reuses that drain"
        );
        scheduled.store(false, Ordering::SeqCst);
        assert!(
            should_schedule(&scheduled),
            "a drain never swallows the notification that follows it"
        );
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
