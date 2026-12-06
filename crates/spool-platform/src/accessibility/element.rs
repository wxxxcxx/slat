use super::attributes::{boolean_attribute, copy_attribute};
use super::controls::set_boolean;
use super::enhanced_ui_report;
use objc2_application_services::{AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{CFArray, CFRetained, CFType};
use spool_domain::{ProcessId, ReadError, Rect, WindowWriteError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) const MESSAGING_TIMEOUT_SECONDS: f32 = 0.5;

/// Title-bar control presses get a much tighter ceiling than ordinary reads.
///
/// A real `AXPress` on `AXMinimizeButton` waits for the whole Dock animation
/// (552–575 ms measured on three real application windows; see
/// `/tmp/minverify/REPORT.md`). The 426 µs figure in the AX survey was a
/// no-op press on an already-minimized window. A 75 ms ceiling keeps a
/// fallback press from freezing the caller for half a second; a timeout is
/// reported as an ineffective control and is never retried.
pub(super) const CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS: f32 = 0.075;

/// Serializes the enhanced-UI probe per application.
///
/// `AXEnhancedUserInterface` is a property of one application element, so two
/// applications' probes are independent: writes reach different applications
/// from different threads (the Accessibility request still runs on that
/// application's main thread), and a process-wide lock would serialize work
/// the system already runs concurrently. An application's probes must stay
/// serialized, because the probe reads the attribute, turns it off, and
/// restores it; two overlapping probes would observe each other's temporary
/// value and could leave the attribute off.
static ENHANCED_UI_WRITE_LOCKS: Mutex<BTreeMap<ProcessId, Arc<Mutex<()>>>> =
    Mutex::new(BTreeMap::new());

pub(super) fn enhanced_ui_write_lock(pid: ProcessId) -> Arc<Mutex<()>> {
    let mut locks = ENHANCED_UI_WRITE_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(locks.entry(pid).or_default())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AXWindowFacts {
    pub frame: Option<Rect>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    pub identifier: Option<String>,
    pub has_titlebar: bool,
    pub min_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_width: Option<f64>,
    pub max_height: Option<f64>,
    pub min_width_known: bool,
    pub min_height_known: bool,
    pub max_width_known: bool,
    pub max_height_known: bool,
    pub is_movable: bool,
    pub is_resizable: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
}

pub(crate) fn accessibility_granted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// One window's Accessibility handle, as the snapshot reads it.
pub(crate) type WindowElement = CFRetained<AXUIElement>;

/// The default Accessibility messaging ceiling for one read.
pub(crate) fn default_messaging_timeout() -> Duration {
    Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS)
}

pub(crate) fn application_element(pid: ProcessId) -> CFRetained<AXUIElement> {
    application_element_with_timeout(pid, MESSAGING_TIMEOUT_SECONDS)
}

/// [`application_element`] with an explicit messaging ceiling.
///
/// The snapshot generation passes its remaining budget so one application that
/// never answers cannot hold a whole generation for the default 500 ms. The
/// ceiling never exceeds [`MESSAGING_TIMEOUT_SECONDS`]: a budget is a cap, not
/// a reason to wait longer than the normal path would.
pub(crate) fn application_element_with_timeout(
    pid: ProcessId,
    timeout: f32,
) -> CFRetained<AXUIElement> {
    let element = unsafe { AXUIElement::new_application(pid.0) };
    unsafe {
        let _ = element.set_messaging_timeout(timeout.clamp(0.001, MESSAGING_TIMEOUT_SECONDS));
    }
    element
}

/// Turn a capture budget into an Accessibility messaging ceiling.
pub(super) fn bounded_messaging_timeout(timeout: Duration) -> f32 {
    timeout
        .as_secs_f32()
        .clamp(0.001, MESSAGING_TIMEOUT_SECONDS)
}

/// Learn whether one application lets its `AXEnhancedUserInterface` be
/// turned off.
///
/// A capability fact about the application, not a precondition of any
/// write: every frame write runs the `size → position → size` protocol
/// whether or not the attribute can change (ADR-0046 §5). It is still worth
/// knowing, because an application that keeps the attribute on animates
/// moves and resizes itself. The first write to an application probes once;
/// a refused disable is diagnosed once per application and remembered. On
/// macOS 27 five probed applications all read the attribute as `true` and
/// settable yet refuse every write with `kAXErrorNotImplemented` (-25208).
pub(crate) fn probe_enhanced_ui_writable(pid: ProcessId) {
    let lock = enhanced_ui_write_lock(pid);
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Another write for this application may have finished the probe while
    // this one waited on the lock; the fact is per application, so reuse it.
    if probed_enhanced_ui_pids().contains(&pid) {
        return;
    }
    let application = application_element(pid);
    check_enhanced_ui(
        enhanced_ui_report::installed(),
        pid,
        || {
            boolean_attribute(&application, "AXEnhancedUserInterface")
                .ok()
                .flatten()
        },
        |value| set_boolean(&application, "AXEnhancedUserInterface", value),
    );
    probed_enhanced_ui_pids().insert(pid);
}

/// The applications whose enhanced-UI attribute has been probed. Bounded by
/// the number of applications written to.
static PROBED_ENHANCED_UI_PIDS: Mutex<BTreeSet<ProcessId>> = Mutex::new(BTreeSet::new());

fn probed_enhanced_ui_pids() -> std::sync::MutexGuard<'static, BTreeSet<ProcessId>> {
    PROBED_ENHANCED_UI_PIDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Turn the application's enhanced-UI attribute off and back on, as a pure
/// decision over an attribute read, an attribute write and a report sink.
///
/// Nothing here may assume the attribute changed. A refused disable is
/// reported once per application and leaves the attribute as it found it.
/// A refused restore is reported too, and is the worse of the two: the
/// attribute did turn off, so the application keeps animating with it off
/// until it is restored. Success is the write that answered, never a
/// readback: a readback reports the value the application serves, and an
/// application that ignores the write still serves `true`, which once read
/// as a confirmed restore.
pub(crate) fn check_enhanced_ui(
    reporter: Option<&enhanced_ui_report::EnhancedUiReporter>,
    pid: ProcessId,
    mut read: impl FnMut() -> Option<bool>,
    mut write: impl FnMut(bool) -> Result<(), WindowWriteError>,
) {
    if read() != Some(true) {
        // Absent, already off, or unreadable: the application does not
        // animate through it, so there is nothing to turn off or restore.
        return;
    }
    let Some(reporter) = reporter else {
        // Nothing to report to, and no write depends on the attribute, so
        // its value is left exactly as the read found it.
        return;
    };
    if let Err(error) = write(false) {
        reporter.report_unwritable(pid, &error.to_string());
        return;
    }
    if let Err(error) = write(true) {
        reporter.report_restore_failed(pid, &error.to_string());
    }
}

pub(crate) fn set_application_hidden(pid: ProcessId, hidden: bool) -> Result<(), String> {
    let application = application_element(pid);
    if hidden {
        set_boolean(&application, "AXFrontmost", true).map_err(|error| error.to_string())?;
    }
    set_boolean(&application, "AXHidden", hidden).map_err(|error| error.to_string())
}

/// `AXHidden` within a capture budget.
///
/// `AXHidden` is an optional attribute: a timeout leaves the fact unknown and
/// the caller falls back to the AppKit answer instead of failing the read.
pub(crate) fn application_is_hidden_within(pid: ProcessId, timeout: Duration) -> Option<bool> {
    boolean_attribute(
        &application_element_with_timeout(pid, bounded_messaging_timeout(timeout)),
        "AXHidden",
    )
    .ok()
    .flatten()
}

pub(crate) fn window_elements(pid: ProcessId) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    window_elements_within(pid, Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS))
}

/// [`window_elements`] within a capture budget.
///
/// The application element and every window element carry the same ceiling, so
/// the window-id and fact reads that follow are bounded too.
pub(crate) fn window_elements_within(
    pid: ProcessId,
    timeout: Duration,
) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    let timeout = bounded_messaging_timeout(timeout);
    let application = application_element_with_timeout(pid, timeout);
    let Some(windows) = copy_attribute(&application, "AXWindows")? else {
        return Ok(Vec::new());
    };
    let windows = windows
        .downcast::<CFArray>()
        .map_err(|_| ReadError::Platform("AXWindows was not an array".into()))?;
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
    let mut output = Vec::with_capacity(windows.len());
    for index in 0..windows.len() {
        let Some(value) = windows.get(index) else {
            continue;
        };
        let Ok(element) = value.downcast::<AXUIElement>() else {
            continue;
        };
        unsafe {
            let _ = element.set_messaging_timeout(timeout);
        }
        output.push(element);
    }
    Ok(output)
}
