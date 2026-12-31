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
//! **One granularity: the single write.** Only a park (`WriteKind::Park`) and
//! its unpark (`WriteKind::Unpark`) wrap their write in
//! [`with_write_suppression`]. Ordinary placements, including each frame of an
//! animated timeline, never touch the attribute. Concurrent park/unpark scopes
//! for one application share a single [`Hold`].
//!
//! Only the first `holding → not holding` transition turns the attribute off,
//! and only the last one restores it. An `Unwritable` capability is learned
//! once per application and diagnosed once, so an application that genuinely
//! ignores the attribute costs one read for the whole process lifetime.

use objc2_application_services::AXUIElement;
use slat_platform_api::legacy::{ProcessId, WindowWriteError};
use std::collections::BTreeMap;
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
    /// Park/unpark write scopes in progress.
    writes: usize,
}

impl Hold {
    /// Whether anything still needs the attribute off.
    pub(super) fn holding(&self) -> bool {
        self.writes > 0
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

/// Run one park/unpark frame write with the application's own animation
/// suppressed, restoring it afterwards on every path.
pub(crate) fn with_write_suppression<T>(pid: ProcessId, run: impl FnOnce() -> T) -> T {
    with_write_suppression_in(pid, &ApplicationIo::new(pid), run)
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
