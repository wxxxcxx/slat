use super::attributes::{boolean_attribute, copy_attribute};
use super::controls::set_boolean;
use objc2_application_services::{AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{CFArray, CFRetained, CFType};
use slat_platform_api::legacy::{ProcessId, ReadError, Rect};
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
    pub tab_group_hash: Option<u64>,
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
