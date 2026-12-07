//! Suppression of one application's own frame animation
//! (`AXEnhancedUserInterface`), at the granularity the caller drives.
//!
//! **The write's answer is not the fact.** On macOS 27
//! `AXUIElementSetAttributeValue(application, "AXEnhancedUserInterface",
//! kCFBooleanFalse)` returns `-25208` (`kAXErrorNotImplemented`) and yet the
//! attribute really turns off. Measured 2026-12-07 on magpie, Google Chrome,
//! Ghostty and Orca: the readback is `false` immediately, still `false` five
//! seconds later, and one large `AXPosition` jump then lands in a single frame
//! instead of tweening through 10–13 intermediate frames
//! (`/tmp/facts-166-eui.md`). Every judgment here is therefore a **readback**.
//! Do not reintroduce an error-code check: it reads a landed suppression as a
//! refusal, reports a false failure, and leaves the application's attribute
//! turned off forever.
//!
//! **Two granularities, one state machine.** An `Animated` timeline holds the
//! suppression open across all its frames ([`begin_timeline`] /
//! [`end_timeline`]): toggling the attribute every frame would double each
//! frame's Accessibility round trips and could let the application restart its
//! own tween between two frames. A one-off `Instant` leg (a park, an unpack
//! landing, a Monocle lift) wraps its single protocol in
//! [`with_write_suppression`]. Both feed one per-application [`Hold`], so a
//! one-off write inside an open timeline costs no Accessibility call at all.
//!
//! Only the first `holding → not holding` transition turns the attribute off,
//! and only the last one restores it. An `Unwritable` capability is learned
//! once per application and diagnosed once, so an application that genuinely
//! ignores the attribute costs one read for the whole process lifetime.

use objc2_application_services::AXUIElement;
use spool_domain::{ProcessId, WindowId, WindowWriteError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use super::controls::set_boolean;
use super::element::application_element;
use super::enhanced_ui_report::{self, EnhancedUiReporter};

/// The attribute that carries an application's own slow-frame animation.
pub(super) const ENHANCED_UI_ATTRIBUTE: &str = "AXEnhancedUserInterface";

/// What one application did when asked to turn the attribute off.
///
/// `Unknown` is the state before the first attempt; nothing is written again
/// for an `Unwritable` application, and nothing is written while a
/// `Suppressible` attribute is already off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Capability {
    #[default]
    Unknown,
    Suppressible,
    Unwritable,
}

/// One application's suppression state.
#[derive(Debug, Default)]
pub(super) struct Hold {
    pub(super) capability: Capability,
    /// We turned the attribute off and still owe the restore.
    pub(super) active: bool,
    /// Timelines holding the suppression open, one entry per window.
    timelines: BTreeSet<WindowId>,
    /// One-off write scopes (`Instant` legs) in progress.
    writes: usize,
}

impl Hold {
    /// Whether anything still needs the attribute off.
    pub(super) fn holding(&self) -> bool {
        self.writes > 0 || !self.timelines.is_empty()
    }
}

/// The two Accessibility calls the state machine needs, so the decisions can
/// be tested without a real application.
pub(super) trait EnhancedUiIo {
    fn read(&self) -> Option<bool>;
    /// Hand the value to the application. The returned error is *not* the
    /// outcome (see the module docs); the caller reads the attribute back.
    fn write(&self, value: bool) -> Result<(), WindowWriteError>;
}

/// The production IO: one application element, read and written per call.
struct ApplicationIo {
    application: objc2_core_foundation::CFRetained<AXUIElement>,
}

impl ApplicationIo {
    fn new(pid: ProcessId) -> Self {
        Self {
            application: application_element(pid),
        }
    }
}

impl EnhancedUiIo for ApplicationIo {
    fn read(&self) -> Option<bool> {
        super::attributes::boolean_attribute(&self.application, ENHANCED_UI_ATTRIBUTE)
            .ok()
            .flatten()
    }

    fn write(&self, value: bool) -> Result<(), WindowWriteError> {
        set_boolean(&self.application, ENHANCED_UI_ATTRIBUTE, value)
    }
}

/// One lock per application: the attribute belongs to one application element,
/// so two applications are independent, while one application's transitions
/// must stay serialized or two writers would observe each other's temporary
/// value.
static HOLDS: Mutex<BTreeMap<ProcessId, Arc<Mutex<Hold>>>> = Mutex::new(BTreeMap::new());

pub(super) fn hold_for(pid: ProcessId) -> Arc<Mutex<Hold>> {
    let mut holds = HOLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(holds.entry(pid).or_default())
}

fn lock_hold(hold: &Arc<Mutex<Hold>>) -> std::sync::MutexGuard<'_, Hold> {
    hold.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Hold the suppression open for one window's animation timeline.
///
/// Idempotent per window: a retarget of the same timeline calls this again and
/// must not open a second scope. The first window to open a timeline turns the
/// attribute off; a second window of the same application joins the open hold.
pub(crate) fn begin_timeline(pid: ProcessId, window_id: WindowId) {
    begin_timeline_in(pid, window_id, &ApplicationIo::new(pid));
}

/// Release one window's timeline hold, restoring the application when the last
/// one ends.
///
/// Every timeline exit path calls this — a completion, an interruption, a
/// degradation — so an abandoned animation cannot leave the attribute off.
pub(crate) fn end_timeline(pid: ProcessId, window_id: WindowId) {
    end_timeline_in(pid, window_id, &ApplicationIo::new(pid));
}

/// Run one `Instant` frame write with the application's own animation
/// suppressed, restoring it afterwards on every path.
pub(crate) fn with_write_suppression<T>(pid: ProcessId, run: impl FnOnce() -> T) -> T {
    with_write_suppression_in(pid, &ApplicationIo::new(pid), run)
}

pub(super) fn begin_timeline_in(pid: ProcessId, window_id: WindowId, io: &dyn EnhancedUiIo) {
    begin_timeline_with(pid, window_id, io, enhanced_ui_report::installed());
}

pub(super) fn begin_timeline_with(
    pid: ProcessId,
    window_id: WindowId,
    io: &dyn EnhancedUiIo,
    reporter: Option<&EnhancedUiReporter>,
) {
    let hold = hold_for(pid);
    let mut state = lock_hold(&hold);
    let was_holding = state.holding();
    state.timelines.insert(window_id);
    if was_holding {
        return;
    }
    suppress(pid, &mut state, reporter, io);
}

pub(super) fn end_timeline_in(pid: ProcessId, window_id: WindowId, io: &dyn EnhancedUiIo) {
    end_timeline_with(pid, window_id, io, enhanced_ui_report::installed());
}

pub(super) fn end_timeline_with(
    pid: ProcessId,
    window_id: WindowId,
    io: &dyn EnhancedUiIo,
    reporter: Option<&EnhancedUiReporter>,
) {
    let hold = hold_for(pid);
    let mut state = lock_hold(&hold);
    if !state.timelines.remove(&window_id) || state.holding() {
        return;
    }
    restore(pid, &mut state, reporter, io);
}

pub(super) fn with_write_suppression_in<T>(
    pid: ProcessId,
    io: &dyn EnhancedUiIo,
    run: impl FnOnce() -> T,
) -> T {
    with_write_suppression_with(pid, io, enhanced_ui_report::installed(), run)
}

pub(super) fn with_write_suppression_with<T>(
    pid: ProcessId,
    io: &dyn EnhancedUiIo,
    reporter: Option<&EnhancedUiReporter>,
    run: impl FnOnce() -> T,
) -> T {
    let hold = hold_for(pid);
    let was_holding = {
        let mut state = lock_hold(&hold);
        let was_holding = state.holding();
        state.writes += 1;
        if !was_holding {
            suppress(pid, &mut state, reporter, io);
        }
        was_holding
    };
    // The write runs outside the lock: it is the application's own Accessibility
    // call and must never hold the state another thread's transition needs.
    let result = run();
    let mut state = lock_hold(&hold);
    state.writes = state.writes.saturating_sub(1);
    if !was_holding && !state.holding() {
        restore(pid, &mut state, reporter, io);
    }
    result
}

/// Turn the attribute off, judged by the readback.
pub(super) fn suppress(
    pid: ProcessId,
    state: &mut Hold,
    reporter: Option<&EnhancedUiReporter>,
    io: &dyn EnhancedUiIo,
) {
    if state.active || state.capability == Capability::Unwritable {
        return;
    }
    match io.read() {
        Some(true) => {
            let _ = io.write(false);
            if io.read() == Some(false) {
                state.active = true;
                state.capability = Capability::Suppressible;
                return;
            }
            state.capability = Capability::Unwritable;
            if let Some(reporter) = reporter {
                reporter.report_unwritable(pid, "readback stays true after the write");
            }
        }
        // The application already serves `false`: it is not animating through
        // the attribute, and turning it back on afterwards would be a change
        // nobody asked for.
        Some(false) => state.capability = Capability::Suppressible,
        None => {}
    }
}

/// Put the attribute back on, judged by the readback, and report the one
/// application whose restore did not land.
pub(super) fn restore(
    pid: ProcessId,
    state: &mut Hold,
    reporter: Option<&EnhancedUiReporter>,
    io: &dyn EnhancedUiIo,
) {
    if !state.active {
        return;
    }
    state.active = false;
    let _ = io.write(true);
    if io.read() != Some(true)
        && let Some(reporter) = reporter
    {
        reporter.report_restore_failed(pid, "readback is not true after the write");
    }
}
