use super::attributes::{
    ax_error, boolean_attribute, copy_attribute, frame, is_attribute_settable,
    size_attribute_outcome, string_attribute, window_id_of,
};
use super::element::{
    AXWindowFacts, MESSAGING_TIMEOUT_SECONDS, accessibility_granted, application_element,
    application_element_with_timeout, bounded_messaging_timeout,
};
use super::limits::{MAX_SIZE_AVAILABILITY, MIN_SIZE_AVAILABILITY};
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFArray, CFRetained, CFType};
use spool_domain::{LiveWindow, ProcessId, ReadError, Window, WindowId};
use std::ptr::NonNull;
use std::time::Duration;

pub(crate) fn locate_window(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let application = application_element(pid);
    // `AXWindows` is the active Space's on-screen subset, so an empty array is
    // not proof the window is gone: the window can be on another Space and
    // still be named by the focused/main-window attribute.
    let Some(windows) = copy_attribute(&application, "AXWindows")? else {
        return single_window_fallback(&application, window_id);
    };
    let Ok(windows) = windows.downcast::<CFArray>() else {
        return Err(ReadError::Platform("AXWindows was not an array".into()));
    };
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
    if windows.is_empty() {
        return single_window_fallback(&application, window_id);
    }
    // One element's identifier read can answer `kAXErrorCannotComplete` while
    // the application is still processing a previous request (the probes issue
    // `AXRaise` / `AXMain` / `AXFocused` back to back). Aborting the whole
    // lookup on that one answer used to hide a perfectly readable target behind
    // an unrelated busy sibling, so an unreadable element is skipped exactly as
    // [`first_matching_candidate`] skips an unreadable fallback attribute: the
    // first read error is only the answer when no element matched, because a
    // failed read is not proof the window is absent (ADR-0032).
    let candidates = (0..windows.len()).filter_map(|index| {
        let value = windows.get(index)?;
        let element = value.downcast::<AXUIElement>().ok()?;
        unsafe {
            let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
        }
        Some(element)
    });
    first_matching_candidate(
        candidates.map(|element| Ok(Some(element))),
        |element| window_id_of(element),
        window_id,
    )
}

/// The window attributes that can still name one window while `AXWindows` is
/// empty. Focused first: that is the window the user is looking at.
const SINGLE_WINDOW_FALLBACK_ATTRIBUTES: [&str; 2] = ["AXFocusedWindow", "AXMainWindow"];

/// Recover one window's element when enumeration returned nothing.
///
/// This is deliberately a single-window fallback, never an enumeration
/// substitute: `AXFocusedWindow` / `AXMainWindow` name at most one window each,
/// and the caller must still prove identity through the resolved CGWindowID.
fn single_window_fallback(
    application: &AXUIElement,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    let candidates = SINGLE_WINDOW_FALLBACK_ATTRIBUTES.into_iter().map(|name| {
        let value = copy_attribute(application, name)?;
        Ok(value
            .and_then(|value| value.downcast::<AXUIElement>().ok())
            .inspect(|element| unsafe {
                let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
            }))
    });
    first_matching_candidate(candidates, |element| window_id_of(element), window_id)
}

/// Pick the first candidate that resolves to `requested`, in order.
///
/// An unreadable candidate is skipped so a missing `AXFocusedWindow` cannot
/// hide a readable `AXMainWindow`; the first read error is only returned when
/// no candidate matched, because a failure to read is not proof the window is
/// absent (ADR-0032).
pub(super) fn first_matching_candidate<T>(
    candidates: impl IntoIterator<Item = Result<Option<T>, ReadError>>,
    mut identity: impl FnMut(&T) -> Result<Option<WindowId>, ReadError>,
    requested: WindowId,
) -> Result<Option<T>, ReadError> {
    let mut first_error = None;
    for candidate in candidates {
        match candidate {
            Ok(Some(candidate)) => match identity(&candidate) {
                Ok(Some(window_id)) if window_id == requested => return Ok(Some(candidate)),
                Ok(_) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            },
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

/// How long one off-Space remote-token scan may run before it gives up.
///

pub(crate) fn read_facts(element: &AXUIElement) -> Result<AXWindowFacts, ReadError> {
    // `AXMinSize` / `AXMaxSize` are unsupported on macOS 27 (see
    // `MIN_SIZE_AVAILABILITY`), so these two reads cost one probe per process
    // and then nothing. `AXIdentifier` deliberately stays a plain read:
    // `kAXErrorNoValue` (-25212) is a legitimate per-window answer, and some
    // applications (Ghostty, Terminal) do expose a value while others do not,
    // so caching a "no identifier" conclusion would break auxiliary-panel
    // detection for every other application.
    let min_size =
        MIN_SIZE_AVAILABILITY.read(&mut || size_attribute_outcome(element, "AXMinSize"))?;
    let max_size =
        MAX_SIZE_AVAILABILITY.read(&mut || size_attribute_outcome(element, "AXMaxSize"))?;
    Ok(AXWindowFacts {
        frame: frame(element),
        title: string_attribute(element, "AXTitle")?.filter(|title| !title.is_empty()),
        subrole: string_attribute(element, "AXSubrole")?,
        identifier: string_attribute(element, "AXIdentifier")?,
        has_titlebar: copy_attribute(element, "AXCloseButton")?.is_some(),
        min_width: min_size.map(|size| size.width).filter(|value| *value > 0.0),
        min_height: min_size
            .map(|size| size.height)
            .filter(|value| *value > 0.0),
        max_width: max_size
            .map(|size| size.width)
            .filter(|value| *value > 0.0 && *value < 50_000.0),
        max_height: max_size
            .map(|size| size.height)
            .filter(|value| *value > 0.0 && *value < 50_000.0),
        min_width_known: min_size.is_some(),
        min_height_known: min_size.is_some(),
        max_width_known: max_size.is_some(),
        max_height_known: max_size.is_some(),
        is_movable: is_attribute_settable(element, "AXPosition")?,
        is_resizable: is_attribute_settable(element, "AXSize")?,
        is_minimized: boolean_attribute(element, "AXMinimized")?.unwrap_or(false),
        is_full_screen: boolean_attribute(element, "AXFullScreen")?.unwrap_or(false),
    })
}

/// [`read_facts`] within a capture budget.
///
/// The ceiling is installed before the first attribute read. `read_facts`
/// propagates the first unreadable attribute, so an element that does not
/// answer costs at most two budget-sized calls instead of the default 500 ms
/// each.
pub(crate) fn read_facts_within(
    element: &AXUIElement,
    timeout: Duration,
) -> Result<AXWindowFacts, ReadError> {
    unsafe {
        let _ = element.set_messaging_timeout(bounded_messaging_timeout(timeout));
    }
    read_facts(element)
}

/// Where [`focused_window`] looks, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusSource {
    /// The AppKit frontmost application's own `AXFocusedWindow`.
    FrontmostApplication(ProcessId),
    /// The system-wide element's `AXFocusedApplication`, then its window.
    SystemWideApplication,
}

/// The focus sources to try, most reliable first.
///
/// The system-wide query is the documented route, and it was the only route
/// used before 2026-11-24. On that host it began answering
/// `kAXErrorCannotComplete` (-25204) on every attempt while the
/// per-application query of every one of the same processes still returned its
/// real window. AppKit names the frontmost application without Accessibility,
/// so it is the first source; the system-wide query stays as the fallback for
/// a machine where AppKit cannot name the application (no frontmost
/// application, or our own process is frontmost).
pub(super) fn focus_sources(
    frontmost: Option<ProcessId>,
    own_process: ProcessId,
) -> Vec<FocusSource> {
    let mut sources = Vec::with_capacity(2);
    if let Some(pid) = frontmost.filter(|pid| pid.0 > 0 && *pid != own_process) {
        sources.push(FocusSource::FrontmostApplication(pid));
    }
    sources.push(FocusSource::SystemWideApplication);
    sources
}

/// Read the traffic-light capabilities of one window without pressing
/// anything.
///
/// A missing or non-element button attribute hides that control. A button that
/// exists must expose `AXPress` and `AXEnabled != false`; the minimize and
/// fullscreen controls additionally accept their settable window attribute as
/// a best-effort fallback, because some applications expose only that.
/// `AXZoomButton` is deliberately ignored: pressing it may zoom rather than
/// enter native full screen.

pub(crate) fn focused_window()
-> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    focused_window_within(Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS))
}

/// [`focused_window`] within a capture budget.
///
/// Focus is one user-facing application, so it normally answers at once. The
/// ceiling exists so a hung frontmost application cannot outlive the capture
/// generation: when it does time out, the publisher keeps the previous focus
/// fact instead of adopting an unknown one.
pub(crate) fn focused_window_within(
    timeout: Duration,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let timeout = bounded_messaging_timeout(timeout);
    let own_process = ProcessId(std::process::id() as i32);
    let frontmost = crate::appkit::frontmost_application_pid().map(ProcessId);
    let mut first_error = None;
    for source in focus_sources(frontmost, own_process) {
        let result = match source {
            FocusSource::FrontmostApplication(pid) => {
                focused_window_of(&application_element_with_timeout(pid, timeout), timeout)
            }
            FocusSource::SystemWideApplication => system_wide_focused_window(timeout),
        };
        match result {
            Ok(Some(focused)) => return Ok(Some(focused)),
            Ok(None) => return Ok(None),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| {
        ReadError::Unavailable("no Accessibility focus source is available".into())
    }))
}

fn system_wide_focused_window(
    timeout: f32,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    let system = unsafe { AXUIElement::new_system_wide() };
    unsafe {
        let _ = system.set_messaging_timeout(timeout);
    }
    let Some(application) = copy_attribute(&system, "AXFocusedApplication")? else {
        return Ok(None);
    };
    let Ok(application) = application.downcast::<AXUIElement>() else {
        return Err(ReadError::Platform(
            "AXFocusedApplication was not an accessibility element".into(),
        ));
    };
    unsafe {
        let _ = application.set_messaging_timeout(timeout);
    }
    focused_window_of(&application, timeout)
}

fn focused_window_of(
    application: &AXUIElement,
    timeout: f32,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    let Some(window) = copy_attribute(application, "AXFocusedWindow")? else {
        return Ok(None);
    };
    let Ok(window) = window.downcast::<AXUIElement>() else {
        return Err(ReadError::Platform(
            "AXFocusedWindow was not an accessibility element".into(),
        ));
    };
    unsafe {
        let _ = window.set_messaging_timeout(timeout);
    }
    let Some(window_id) = window_id_of(&window)? else {
        return Ok(None);
    };
    let mut pid = 0_i32;
    let error = unsafe { AXUIElement::pid(&window, NonNull::from(&mut pid)) };
    if error != AXError::Success {
        return Err(ax_error(error, "reading the focused window PID"));
    }
    Ok(Some((window_id, ProcessId(pid), window)))
}

pub(crate) fn is_standard_window(facts: &AXWindowFacts) -> Option<bool> {
    facts
        .subrole
        .as_deref()
        .map(|subrole| subrole == "AXStandardWindow")
}

pub(crate) fn live_window(
    window: Window,
    facts: Option<&AXWindowFacts>,
    hidden: bool,
) -> LiveWindow {
    LiveWindow {
        window,
        frame: facts.and_then(|facts| facts.frame),
        title: facts.and_then(|facts| facts.title.clone()),
        subrole: facts.and_then(|facts| facts.subrole.clone()),
        identifier: facts.and_then(|facts| facts.identifier.clone()),
        has_titlebar: facts.is_some_and(|facts| facts.has_titlebar),
        is_movable: facts.is_some_and(|facts| facts.is_movable),
        is_resizable: facts.is_some_and(|facts| facts.is_resizable),
        is_minimized: facts.is_some_and(|facts| facts.is_minimized),
        is_full_screen: facts.is_some_and(|facts| facts.is_full_screen),
        is_hidden: hidden,
    }
}

/// The system's focused window read directly, without a full snapshot
/// generation.
///
/// `ApplicationActivated` names the new frontmost application immediately, but
/// the window inventory that carries `focused` is captured on a background
/// thread and can lag by over a second. This reads only the two cheap
/// questions that name the window — AppKit's frontmost application and that
/// application's `AXFocusedWindow` — and deliberately skips the remaining
/// facts: every caller of the event-time fact needs only the window identity.
pub(crate) fn focused_live_window() -> Result<Option<LiveWindow>, ReadError> {
    let Some((window_id, pid, _element)) = focused_window()? else {
        return Ok(None);
    };
    Ok(Some(live_window(
        Window {
            id: window_id,
            pid,
            app_name: None,
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        None,
        crate::appkit::app_is_hidden(pid.0),
    )))
}
