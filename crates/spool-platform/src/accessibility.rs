use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSSize};
use spool_domain::{
    ControlAvailability, LiveWindow, ProcessId, ReadError, Rect, StandInControlCapabilities,
    Window, WindowId, WindowLimits, WindowLimitsAvailability, WindowWriteError,
};
use std::ptr::{self, NonNull};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const MESSAGING_TIMEOUT_SECONDS: f32 = 0.5;

/// Title-bar control presses get a much tighter ceiling than ordinary reads.
///
/// A real `AXPress` on `AXMinimizeButton` waits for the whole Dock animation
/// (552–575 ms measured on three real application windows; see
/// `/tmp/minverify/REPORT.md`). The 426 µs figure in the AX survey was a
/// no-op press on an already-minimized window. A 75 ms ceiling keeps a
/// fallback press from freezing the caller for half a second; a timeout is
/// reported as an ineffective control and is never retried.
const CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS: f32 = 0.075;

/// How long a minimize write may take to appear in `AXMinimized` before the
/// title-bar button is offered. The write itself is sub-millisecond; the fact
/// is what can lag, so this bounds the wait rather than guessing it.
const MINIMIZE_CONFIRM_TIMEOUT: Duration = Duration::from_millis(200);

/// Full screen runs a system transition, so its fact gets a longer window. It
/// is still bounded: the confirmation never waits on the animation itself.
const FULLSCREEN_CONFIRM_TIMEOUT: Duration = Duration::from_millis(500);

/// How often a bounded confirmation window re-reads its fact.
const CONTROL_CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(5);

static ENHANCED_UI_WRITE_LOCK: Mutex<()> = Mutex::new(());

const AVAILABILITY_UNKNOWN: u8 = 0;
const AVAILABILITY_AVAILABLE: u8 = 1;
const AVAILABILITY_UNSUPPORTED: u8 = 2;

/// Process-wide memory of whether one optional AX attribute can answer.
///
/// `AXMinSize` / `AXMaxSize` are absent from every macOS 27 window element the
/// AX survey probed (five applications, ten reads per attribute wherever a
/// window was reachable, none among the 28–29 advertised attribute names; see
/// `.scratch/ax-api-survey/ax-limits-availability.md`). Accessibility reports
/// that as `kAXErrorAttributeUnsupported` (-25205), a property of the element
/// type rather than of one window: no later window can answer either. Paying
/// that discovery once per process instead of once per window per snapshot
/// generation is the whole point of this cache.
///
/// Only an explicit `AttributeUnsupported` answer is remembered as
/// unsupported. A timeout or a permission denial leaves the attribute unknown
/// so the next read retries, and any answered read records `Available`; every
/// later window is still read because the value is per-window.
#[derive(Debug)]
pub(crate) struct AttributeAvailabilityCache {
    state: AtomicU8,
}

impl AttributeAvailabilityCache {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(AVAILABILITY_UNKNOWN),
        }
    }

    pub(crate) fn state(&self) -> AttributeAvailability {
        match self.state.load(Ordering::Relaxed) {
            AVAILABILITY_AVAILABLE => AttributeAvailability::Available,
            AVAILABILITY_UNSUPPORTED => AttributeAvailability::Unsupported,
            _ => AttributeAvailability::Unknown,
        }
    }

    /// Read through the cache.
    ///
    /// While support is unknown this runs `read` once and remembers the
    /// conclusion; afterwards an unsupported attribute costs no AX round trip
    /// at all. Two threads racing the first probe can both read, but the
    /// conclusion they store is the same, so the cost is bounded and the state
    /// never regresses.
    fn read<T>(&self, read: &mut impl FnMut() -> AttributeRead<T>) -> Result<Option<T>, ReadError> {
        match self.state() {
            AttributeAvailability::Unsupported => Ok(None),
            AttributeAvailability::Available => apply_attribute_read(read()),
            AttributeAvailability::Unknown => {
                let outcome = read();
                match &outcome {
                    AttributeRead::Read(_) => {
                        self.state.store(AVAILABILITY_AVAILABLE, Ordering::Relaxed)
                    }
                    AttributeRead::Unsupported => self
                        .state
                        .store(AVAILABILITY_UNSUPPORTED, Ordering::Relaxed),
                    // An unreadable attempt says nothing about support, so the
                    // next read probes again instead of skipping forever.
                    AttributeRead::Failed(_) => {}
                }
                apply_attribute_read(outcome)
            }
        }
    }
}

/// A process-wide cache shared by every window and every `SystemDesktop`.
static MIN_SIZE_AVAILABILITY: AttributeAvailabilityCache = AttributeAvailabilityCache::new();
static MAX_SIZE_AVAILABILITY: AttributeAvailabilityCache = AttributeAvailabilityCache::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttributeAvailability {
    Unknown,
    Available,
    Unsupported,
}

/// One attempt to read an optional AX attribute.
#[derive(Debug)]
enum AttributeRead<T> {
    /// Accessibility answered. `None` is a legitimate `kAXErrorNoValue`.
    Read(Option<T>),
    /// `kAXErrorAttributeUnsupported`: this element type does not have it.
    Unsupported,
    /// The read failed for a reason that may clear; retry on a later read.
    Failed(ReadError),
}

fn apply_attribute_read<T>(outcome: AttributeRead<T>) -> Result<Option<T>, ReadError> {
    match outcome {
        AttributeRead::Read(value) => Ok(value),
        AttributeRead::Unsupported => Ok(None),
        AttributeRead::Failed(error) => Err(error),
    }
}

/// Whether Accessibility can report window size limits at all on this host.
///
/// Both attributes must have concluded `Unsupported` before the answer is
/// [`WindowLimitsAvailability::WindowServerOnly`]; one supported attribute still
/// makes Accessibility a source.
pub(crate) fn window_limits_availability() -> WindowLimitsAvailability {
    combine_window_limits_availability(MIN_SIZE_AVAILABILITY.state(), MAX_SIZE_AVAILABILITY.state())
}

fn combine_window_limits_availability(
    min: AttributeAvailability,
    max: AttributeAvailability,
) -> WindowLimitsAvailability {
    match (min, max) {
        (AttributeAvailability::Unsupported, AttributeAvailability::Unsupported) => {
            WindowLimitsAvailability::WindowServerOnly
        }
        (AttributeAvailability::Available, _) | (_, AttributeAvailability::Available) => {
            WindowLimitsAvailability::Accessibility
        }
        _ => WindowLimitsAvailability::Unknown,
    }
}

unsafe extern "C" {
    fn _AXUIElementGetWindow(element: &AXUIElement, window_id: *mut u32) -> AXError;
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

pub(crate) fn application_element(pid: ProcessId) -> CFRetained<AXUIElement> {
    let element = unsafe { AXUIElement::new_application(pid.0) };
    unsafe {
        let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
    }
    element
}

/// Temporarily disables the undocumented enhanced-UI attribute around one
/// complete frame-write protocol. The attribute is advisory: unsupported or
/// unreadable applications continue through the normal AX path. A confirmed
/// restoration failure is surfaced after the frame operation completes.
pub(crate) fn with_enhanced_ui_disabled<T>(
    pid: ProcessId,
    operation: impl FnOnce() -> Result<T, WindowWriteError>,
) -> Result<T, WindowWriteError> {
    let _guard = ENHANCED_UI_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let application = application_element(pid);
    let original = boolean_attribute(&application, "AXEnhancedUserInterface")
        .ok()
        .flatten();
    let attempted = original == Some(true);
    if attempted {
        let _ = set_boolean(&application, "AXEnhancedUserInterface", false);
    }
    let operation_result = operation();
    let restored = if attempted {
        let restore_result = set_boolean(&application, "AXEnhancedUserInterface", true);
        let confirmed = boolean_attribute(&application, "AXEnhancedUserInterface")
            .ok()
            .flatten()
            == Some(true);
        if !confirmed {
            Some(restore_result.err().unwrap_or_else(|| {
                WindowWriteError::Platform(format!(
                    "AXEnhancedUserInterface restoration was not confirmed for pid {}",
                    pid.0
                ))
            }))
        } else {
            None
        }
    } else {
        None
    };
    match operation_result {
        Ok(value) => match restored {
            Some(error) => Err(error),
            None => Ok(value),
        },
        Err(error) => Err(error),
    }
}

pub(crate) fn set_application_hidden(pid: ProcessId, hidden: bool) -> Result<(), String> {
    let application = application_element(pid);
    if hidden {
        set_boolean(&application, "AXFrontmost", true).map_err(|error| error.to_string())?;
    }
    set_boolean(&application, "AXHidden", hidden).map_err(|error| error.to_string())
}

pub(crate) fn application_is_hidden(pid: ProcessId) -> Option<bool> {
    boolean_attribute(&application_element(pid), "AXHidden")
        .ok()
        .flatten()
}

pub(crate) fn window_elements(pid: ProcessId) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    let application = application_element(pid);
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
            let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
        }
        output.push(element);
    }
    Ok(output)
}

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
    for index in 0..windows.len() {
        let Some(value) = windows.get(index) else {
            continue;
        };
        let Ok(element) = value.downcast::<AXUIElement>() else {
            continue;
        };
        unsafe {
            let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
        }
        if window_id_of(&element)? == Some(window_id) {
            return Ok(Some(element));
        }
    }
    Ok(None)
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
fn first_matching_candidate<T>(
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
pub(crate) fn focus_sources(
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
pub(crate) fn control_capabilities(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<StandInControlCapabilities>, ReadError> {
    let Some(window) = locate_window(pid, window_id)? else {
        return Ok(None);
    };
    Ok(Some(resolve_control_capabilities(
        button_availability(&window, "AXCloseButton")?,
        button_availability(&window, "AXMinimizeButton")?,
        button_availability(&window, "AXFullScreenButton")?,
        is_attribute_settable(&window, "AXMinimized")?,
        is_attribute_settable(&window, "AXFullScreen")?,
        boolean_attribute(&window, "AXFullScreen")?.unwrap_or(false),
    )))
}

/// Pure capability policy: a button element wins; otherwise the settable
/// window attribute is the best-effort fallback for minimize/fullscreen.
/// `AXZoomButton` is deliberately absent, because pressing it may zoom rather
/// than enter native full screen.
fn resolve_control_capabilities(
    close: ControlAvailability,
    minimize_button: ControlAvailability,
    fullscreen_button: ControlAvailability,
    minimized_settable: bool,
    fullscreen_settable: bool,
    is_full_screen: bool,
) -> StandInControlCapabilities {
    let minimize = if minimize_button.available {
        minimize_button
    } else if minimized_settable {
        ControlAvailability::available()
    } else {
        minimize_button
    };
    let fullscreen = if fullscreen_button.available {
        fullscreen_button
    } else if fullscreen_settable {
        ControlAvailability::available()
    } else {
        fullscreen_button
    };
    StandInControlCapabilities {
        close,
        minimize,
        fullscreen,
        is_full_screen,
    }
}

fn button_availability(
    window: &AXUIElement,
    attribute: &str,
) -> Result<ControlAvailability, ReadError> {
    button_availability_with_timeout(window, attribute, MESSAGING_TIMEOUT_SECONDS)
}

/// [`button_availability`] with an explicit ceiling for the button's own
/// `AXEnabled` / action reads, so the whole fallback path is bounded.
fn button_availability_with_timeout(
    window: &AXUIElement,
    attribute: &str,
    timeout: f32,
) -> Result<ControlAvailability, ReadError> {
    let Some(value) = copy_attribute(window, attribute)? else {
        return Ok(ControlAvailability::missing());
    };
    let Ok(button) = value.downcast::<AXUIElement>() else {
        return Ok(ControlAvailability::missing());
    };
    unsafe {
        let _ = button.set_messaging_timeout(timeout);
    }
    if !button_supports_press(&button)? {
        return Ok(ControlAvailability::missing());
    }
    let enabled = boolean_attribute(&button, "AXEnabled")?.unwrap_or(true);
    Ok(ControlAvailability {
        available: true,
        enabled,
    })
}

fn button_supports_press(button: &AXUIElement) -> Result<bool, ReadError> {
    let mut raw: *const CFArray = ptr::null();
    let error = unsafe { button.copy_action_names(NonNull::from(&mut raw)) };
    match error {
        AXError::Success => {
            let Some(pointer) = NonNull::new(raw as *mut CFArray) else {
                return Ok(false);
            };
            let names = unsafe { CFRetained::from_raw(pointer) };
            let names = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(names) };
            for index in 0..names.len() {
                let Some(name) = names.get(index) else {
                    continue;
                };
                if name
                    .downcast::<CFString>()
                    .is_ok_and(|name| name.to_string() == "AXPress")
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        AXError::NoValue | AXError::AttributeUnsupported | AXError::ActionUnsupported => Ok(false),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout("AX button actions".into())),
        other => Err(ax_error(other, "AX button actions")),
    }
}

/// The window the system considers focused.
///
/// Each source is read in order. The first source that answers wins; an
/// unreadable source is skipped, and the first error is returned only when
/// every source failed. A readable "this application has no focused window" is
/// an answer, not a failure: the next source would name the same application.
pub(crate) fn focused_window()
-> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let own_process = ProcessId(std::process::id() as i32);
    let frontmost = crate::appkit::frontmost_application_pid().map(ProcessId);
    let mut first_error = None;
    for source in focus_sources(frontmost, own_process) {
        let result = match source {
            FocusSource::FrontmostApplication(pid) => focused_window_of(&application_element(pid)),
            FocusSource::SystemWideApplication => system_wide_focused_window(),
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

fn system_wide_focused_window()
-> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    let system = unsafe { AXUIElement::new_system_wide() };
    unsafe {
        let _ = system.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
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
        let _ = application.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
    }
    focused_window_of(&application)
}

fn focused_window_of(
    application: &AXUIElement,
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
        let _ = window.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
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

pub(crate) fn set_position(
    element: &AXUIElement,
    name: &str,
    origin: spool_domain::Point,
) -> Result<(), WindowWriteError> {
    let mut point = NSPoint::new(origin.x, origin.y);
    let value = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut point).cast()) }
        .ok_or_else(|| WindowWriteError::Platform("AXPosition could not be encoded".into()))?;
    set_attribute(element, name, value.into())
}

pub(crate) fn set_size(
    element: &AXUIElement,
    name: &str,
    size: spool_domain::Size,
) -> Result<(), WindowWriteError> {
    let mut ns_size = NSSize::new(size.width, size.height);
    let value = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut ns_size).cast()) }
        .ok_or_else(|| WindowWriteError::Platform("AXSize could not be encoded".into()))?;
    set_attribute(element, name, value.into())
}

pub(crate) fn set_boolean(
    element: &AXUIElement,
    name: &str,
    value: bool,
) -> Result<(), WindowWriteError> {
    let value: CFRetained<CFType> = CFBoolean::new(value).into();
    set_attribute(element, name, value)
}

/// Press one of the standard title-bar buttons exposed as a window attribute.
pub(crate) fn press_window_button(
    window: &AXUIElement,
    attribute: &str,
) -> Result<(), WindowWriteError> {
    press_window_button_with_timeout(window, attribute, MESSAGING_TIMEOUT_SECONDS)
}

/// [`press_window_button`] with an explicit Accessibility messaging timeout.
///
/// The timeout is set on the button element itself, so a press that waits for
/// an animation returns `kAXErrorCannotComplete` at the ceiling instead of
/// holding the caller.
fn press_window_button_with_timeout(
    window: &AXUIElement,
    attribute: &str,
    timeout: f32,
) -> Result<(), WindowWriteError> {
    let Some(value) = copy_attribute(window, attribute)
        .map_err(|error| WindowWriteError::Platform(error.to_string()))?
    else {
        return Err(WindowWriteError::Platform(format!(
            "window does not expose {attribute}"
        )));
    };
    let button = value.downcast::<AXUIElement>().map_err(|_| {
        WindowWriteError::Platform(format!("{attribute} was not an accessibility element"))
    })?;
    unsafe {
        let _ = button.set_messaging_timeout(timeout);
    }
    perform_action(&button, "AXPress")
}

/// The outcome of offering a control's title-bar button before its settable
/// window attribute.
#[derive(Debug)]
pub(crate) enum ControlButtonAttempt {
    /// The button was present, enabled, and accepted `AXPress`.
    Pressed,
    /// The button was never pressed because it is missing, disabled, or does
    /// not expose `AXPress`. The reason is kept for the fallback diagnostic.
    Unavailable(String),
    /// The button was pressed into a platform refusal.
    Refused(WindowWriteError),
}

/// Press a control's title-bar button when the window exposes it enabled.
///
/// The button is never the default path: writing the settable window attribute
/// costs well under a millisecond, while a real press waits for the system
/// animation. This is the bounded fallback, so its element gets the short
/// [`CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS`] ceiling. A missing, disabled,
/// or non-pressable button is reported as unavailable so the diagnostic can
/// name the stage.
pub(crate) fn press_window_control(window: &AXUIElement, attribute: &str) -> ControlButtonAttempt {
    resolve_button_attempt(
        attribute,
        button_availability_with_timeout(
            window,
            attribute,
            CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS,
        )
        .map_err(|error| error.to_string()),
        || {
            press_window_button_with_timeout(
                window,
                attribute,
                CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS,
            )
        },
    )
}

/// Pure half of [`press_window_control`]: decide from the read availability
/// whether the button may be pressed at all.
fn resolve_button_attempt(
    attribute: &str,
    availability: Result<ControlAvailability, String>,
    press: impl FnOnce() -> Result<(), WindowWriteError>,
) -> ControlButtonAttempt {
    match availability {
        Ok(availability) if availability.is_actionable() => match press() {
            Ok(()) => ControlButtonAttempt::Pressed,
            Err(error) => ControlButtonAttempt::Refused(error),
        },
        Ok(availability) => {
            ControlButtonAttempt::Unavailable(unavailable_control_reason(attribute, availability))
        }
        Err(reason) => {
            ControlButtonAttempt::Unavailable(format!("{attribute} could not be read: {reason}"))
        }
    }
}

fn unavailable_control_reason(attribute: &str, availability: ControlAvailability) -> String {
    if availability.available {
        format!("{attribute} is disabled")
    } else {
        format!("window exposes no pressable {attribute}")
    }
}

/// The bounded window a write's fact has to arrive inside.
///
/// Production uses [`PollingWindow`]. Deterministic tests substitute a
/// scripted implementation, so the decision runs without sleeping.
trait ConfirmationWindow {
    /// Whether the window has elapsed.
    fn expired(&self) -> bool;
    /// Wait one poll interval before the next fact read.
    fn wait(&mut self);
}

/// A real confirmation window: [`CONTROL_CONFIRM_POLL_INTERVAL`] between reads
/// until the timeout, never a single long sleep.
struct PollingWindow {
    deadline: Instant,
}

impl PollingWindow {
    fn after(timeout: Duration) -> Self {
        Self {
            deadline: Instant::now() + timeout,
        }
    }
}

impl ConfirmationWindow for PollingWindow {
    fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn wait(&mut self) {
        std::thread::sleep(CONTROL_CONFIRM_POLL_INTERVAL);
    }
}

/// Read the fact once, then once per poll interval until the window elapses.
///
/// The first read is unconditional: a write the system reflected synchronously
/// costs no sleep at all, which is what keeps the common dispatch sub-20 ms.
/// The window bounds only the case where the fact never arrives.
fn await_fact(window: &mut impl ConfirmationWindow, mut confirm: impl FnMut() -> bool) -> bool {
    loop {
        if confirm() {
            return true;
        }
        if window.expired() {
            return false;
        }
        window.wait();
    }
}

/// Why the write side did not settle the control.
///
/// Kept apart so the fallback diagnostic can say whether the write was refused
/// or accepted-but-never-reflected, the two failure classes a single
/// `Result` would collapse.
enum ControlWriteOutcome {
    /// The write was accepted but the fact never arrived inside its window.
    Unconfirmed,
    /// The write was refused outright.
    Rejected(WindowWriteError),
}

/// The one order both controls share: write first, confirm inside a bounded
/// window, and only then offer the title-bar button.
///
/// `press` is the bounded fallback, so it runs at most once and never on a
/// confirmed write. Every terminal failure names the stage that failed: a
/// refused write keeps its variant, an accepted-but-unconfirmed write names
/// the missing fact, and the button's own reason is appended.
fn finish_control_write_first(
    write: impl FnOnce() -> Result<(), WindowWriteError>,
    confirm: impl FnMut() -> bool,
    window: &mut impl ConfirmationWindow,
    press: impl FnOnce() -> ControlButtonAttempt,
    unconfirmed: &str,
) -> Result<(), WindowWriteError> {
    let outcome = match write() {
        Ok(()) if await_fact(window, confirm) => return Ok(()),
        Ok(()) => ControlWriteOutcome::Unconfirmed,
        Err(error) => ControlWriteOutcome::Rejected(error),
    };
    let attempt = press();
    match outcome {
        ControlWriteOutcome::Rejected(primary) => merge_rejected_write(primary, attempt),
        ControlWriteOutcome::Unconfirmed => merge_unconfirmed_write(unconfirmed, attempt),
    }
}

/// Merge a refused write with the button fallback, keeping the write's variant
/// primary (a denied Accessibility request must stay denied).
fn merge_rejected_write(
    primary: WindowWriteError,
    attempt: ControlButtonAttempt,
) -> Result<(), WindowWriteError> {
    match attempt {
        ControlButtonAttempt::Pressed => Ok(()),
        ControlButtonAttempt::Unavailable(reason) => Err(merge_platform_error(primary, reason)),
        ControlButtonAttempt::Refused(button) => {
            Err(merge_platform_error(primary, button.to_string()))
        }
    }
}

/// Merge an accepted-but-unconfirmed write with the button fallback. The
/// unconfirmed reason is the primary diagnostic here.
fn merge_unconfirmed_write(
    unconfirmed: &str,
    attempt: ControlButtonAttempt,
) -> Result<(), WindowWriteError> {
    match attempt {
        ControlButtonAttempt::Pressed => Ok(()),
        ControlButtonAttempt::Unavailable(reason) => Err(WindowWriteError::Platform(format!(
            "{unconfirmed}; {reason}"
        ))),
        ControlButtonAttempt::Refused(button) => Err(WindowWriteError::Platform(format!(
            "{unconfirmed}; {button}"
        ))),
    }
}

/// Bound every Accessibility call a control makes on a window element.
///
/// Elements are created per call, so this ceiling does not leak into later
/// readers. It is what keeps the confirmation window meaningful: one stalled
/// read can cost at most the control ceiling instead of the ordinary 500 ms
/// read timeout.
fn bound_control_messaging_timeout(element: &AXUIElement) {
    unsafe {
        let _ = element.set_messaging_timeout(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS);
    }
}

/// Minimize through the settable `AXMinimized` attribute, confirming the fact
/// inside a bounded window before offering the title-bar button.
pub(crate) fn minimize_window(
    window: &AXUIElement,
    confirm: impl FnMut() -> bool,
) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    finish_control_write_first(
        || set_boolean(window, "AXMinimized", true),
        confirm,
        &mut PollingWindow::after(MINIMIZE_CONFIRM_TIMEOUT),
        || press_window_control(window, "AXMinimizeButton"),
        "AXMinimized did not take effect",
    )
}

/// Enter native full screen through the settable `AXFullScreen` attribute,
/// confirming inside a longer bounded window before offering the title-bar
/// button. It is never written when the attribute is not settable; a button-only
/// window goes straight to the bounded press.
pub(crate) fn enter_fullscreen(
    window: &AXUIElement,
    confirm: impl FnMut() -> bool,
) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    let settable = is_attribute_settable(window, "AXFullScreen");
    finish_control_write_first(
        || match settable {
            Ok(true) => set_boolean(window, "AXFullScreen", true),
            Ok(false) => Err(WindowWriteError::Platform(
                "AXFullScreen is not settable".into(),
            )),
            Err(error) => Err(map_read_error(error)),
        },
        confirm,
        &mut PollingWindow::after(FULLSCREEN_CONFIRM_TIMEOUT),
        || press_window_control(window, "AXFullScreenButton"),
        "AXFullScreen did not take effect",
    )
}

/// The window's current minimized fact, or `None` when it cannot be read.
pub(crate) fn window_is_minimized(window: &AXUIElement) -> Option<bool> {
    bound_control_messaging_timeout(window);
    boolean_attribute(window, "AXMinimized").ok().flatten()
}

/// The window's current full-screen fact, or `None` when it cannot be read.
pub(crate) fn window_is_full_screen(window: &AXUIElement) -> Option<bool> {
    bound_control_messaging_timeout(window);
    boolean_attribute(window, "AXFullScreen").ok().flatten()
}

fn map_read_error(error: ReadError) -> WindowWriteError {
    match error {
        ReadError::AccessibilityDenied => WindowWriteError::AccessibilityDenied,
        other => WindowWriteError::Platform(other.to_string()),
    }
}

/// Keep the primary failure's variant (a denied Accessibility request stays
/// denied, a vanished window stays not-found) and append the fallback reason
/// so the diagnostic still names both attempts.
fn merge_platform_error(primary: WindowWriteError, fallback: String) -> WindowWriteError {
    match primary {
        WindowWriteError::Platform(reason) => {
            WindowWriteError::Platform(format!("{reason}; {fallback}"))
        }
        other => other,
    }
}

pub(crate) fn perform_action(element: &AXUIElement, action: &str) -> Result<(), WindowWriteError> {
    let error = unsafe { element.perform_action(&CFString::from_str(action)) };
    write_result(error, action)
}

fn set_attribute(
    element: &AXUIElement,
    name: &str,
    value: CFRetained<CFType>,
) -> Result<(), WindowWriteError> {
    let error = unsafe { element.set_attribute_value(&CFString::from_str(name), &value) };
    write_result(error, name)
}

fn write_result(error: AXError, operation: &str) -> Result<(), WindowWriteError> {
    match error {
        AXError::Success => Ok(()),
        AXError::APIDisabled => Err(WindowWriteError::AccessibilityDenied),
        AXError::CannotComplete => {
            Err(WindowWriteError::Platform(format!("{operation} timed out")))
        }
        other => Err(WindowWriteError::Platform(format!(
            "{operation} failed with AXError({})",
            other.0
        ))),
    }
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

pub(crate) fn apply_attribute_limits(limits: &mut WindowLimits, facts: &AXWindowFacts) {
    *limits = limits.conservative_merge(WindowLimits {
        min_width: facts.min_width,
        min_height: facts.min_height,
        max_width: facts.max_width,
        max_height: facts.max_height,
        min_width_known: facts.min_width_known,
        min_height_known: facts.min_height_known,
        max_width_known: facts.max_width_known,
        max_height_known: facts.max_height_known,
    });
}

fn is_attribute_settable(element: &AXUIElement, name: &str) -> Result<bool, ReadError> {
    let attribute = CFString::from_str(name);
    let mut settable: u8 = 0;
    let error = unsafe { element.is_attribute_settable(&attribute, NonNull::from(&mut settable)) };
    match error {
        AXError::Success => Ok(settable != 0),
        AXError::NoValue | AXError::AttributeUnsupported => Ok(false),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout(format!("AX attribute {name}"))),
        other => Err(ax_error(other, name)),
    }
}

fn boolean_attribute(element: &AXUIElement, name: &str) -> Result<Option<bool>, ReadError> {
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    value
        .downcast::<CFBoolean>()
        .map(|value| Some(value.value()))
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not a boolean")))
}

pub(crate) fn copy_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<CFRetained<CFType>>, ReadError> {
    copy_attribute_with_error(element, name).1
}

/// [`copy_attribute`] with the raw AX error retained.
///
/// The cache that keeps `AXMinSize` / `AXMaxSize` from being read on every
/// snapshot must tell `kAXErrorAttributeUnsupported` (the attribute does not
/// exist on this element type) apart from `kAXErrorNoValue` (the attribute
/// exists and legitimately has no value).
fn copy_attribute_with_error(
    element: &AXUIElement,
    name: &str,
) -> (AXError, Result<Option<CFRetained<CFType>>, ReadError>) {
    let attribute = CFString::from_str(name);
    let mut raw: *const CFType = ptr::null();
    let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw)) };
    let result = match error {
        AXError::Success => NonNull::new(raw as *mut CFType)
            .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
            .map(Some)
            .ok_or_else(|| ReadError::Platform(format!("AX attribute {name} returned null"))),
        AXError::NoValue | AXError::AttributeUnsupported => Ok(None),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout(format!("AX attribute {name}"))),
        other => Err(ax_error(other, name)),
    };
    (error, result)
}

/// Read an optional size attribute, keeping "unsupported" distinct.
fn size_attribute_outcome(element: &AXUIElement, name: &str) -> AttributeRead<spool_domain::Size> {
    let (error, result) = copy_attribute_with_error(element, name);
    if error == AXError::AttributeUnsupported {
        return AttributeRead::Unsupported;
    }
    let value = match result {
        Ok(Some(value)) => value,
        Ok(None) => return AttributeRead::Read(None),
        Err(error) => return AttributeRead::Failed(error),
    };
    let value = match value.downcast::<AXValue>() {
        Ok(value) => value,
        Err(_) => {
            return AttributeRead::Failed(ReadError::Platform(format!(
                "AX attribute {name} was not an AXValue"
            )));
        }
    };
    let mut size = NSSize::new(0.0, 0.0);
    if unsafe { value.value(AXValueType::CGSize, NonNull::from(&mut size).cast()) } {
        AttributeRead::Read(Some(spool_domain::Size::new(size.width, size.height)))
    } else {
        AttributeRead::Failed(ReadError::Platform(format!(
            "AX attribute {name} could not decode a size"
        )))
    }
}

fn string_attribute(element: &AXUIElement, name: &str) -> Result<Option<String>, ReadError> {
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    value
        .downcast::<CFString>()
        .map(|value| Some(value.to_string()))
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not a string")))
}

fn size_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<spool_domain::Size>, ReadError> {
    // The frame reads `AXSize`, which is supported everywhere; mapping an
    // unsupported answer to `None` keeps its historical shape.
    apply_attribute_read(size_attribute_outcome(element, name))
}

fn frame(element: &AXUIElement) -> Option<Rect> {
    let position = point_attribute(element, "AXPosition").ok().flatten()?;
    let size = size_attribute(element, "AXSize").ok().flatten()?;
    Some(Rect::new(position.x, position.y, size.width, size.height))
}

fn point_attribute(element: &AXUIElement, name: &str) -> Result<Option<NSPoint>, ReadError> {
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    let value = value
        .downcast::<AXValue>()
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not an AXValue")))?;
    let mut point = NSPoint::new(0.0, 0.0);
    if unsafe { value.value(AXValueType::CGPoint, NonNull::from(&mut point).cast()) } {
        Ok(Some(point))
    } else {
        Err(ReadError::Platform(format!(
            "AX attribute {name} could not decode a point"
        )))
    }
}

pub(crate) fn window_id_of(element: &AXUIElement) -> Result<Option<WindowId>, ReadError> {
    let mut window_id = 0_u32;
    let error = unsafe { _AXUIElementGetWindow(element, &mut window_id) };
    match error {
        AXError::Success if window_id != 0 => Ok(Some(WindowId(window_id))),
        AXError::Success | AXError::NoValue | AXError::InvalidUIElement => Ok(None),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout("AX window identifier".into())),
        other => Err(ax_error(other, "AX window identifier")),
    }
}

fn ax_error(error: AXError, operation: &str) -> ReadError {
    if error == AXError::APIDisabled {
        ReadError::AccessibilityDenied
    } else if error == AXError::CannotComplete {
        ReadError::Timeout(operation.into())
    } else {
        ReadError::Platform(format!("{operation} failed with AXError({})", error.0))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AXWindowFacts, CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, CONTROL_CONFIRM_POLL_INTERVAL,
        ConfirmationWindow, ControlAvailability, ControlButtonAttempt, FULLSCREEN_CONFIRM_TIMEOUT,
        FocusSource, MESSAGING_TIMEOUT_SECONDS, MINIMIZE_CONFIRM_TIMEOUT,
        StandInControlCapabilities, apply_attribute_limits, await_fact, ax_error,
        finish_control_write_first, first_matching_candidate, focus_sources, merge_rejected_write,
        merge_unconfirmed_write, resolve_button_attempt, resolve_control_capabilities,
    };
    use objc2_application_services::AXError;
    use spool_domain::{ProcessId, ReadError, WindowId, WindowLimits, WindowWriteError};
    use std::cell::Cell;
    use std::time::Duration;

    /// `-25204` (`kAXErrorCannotComplete`) from the system-wide element must
    /// not be the only way to name the focused window: AppKit's frontmost
    /// application is tried first, and the system-wide query stays as the
    /// fallback.
    #[test]
    fn the_frontmost_application_is_read_before_the_system_wide_element() {
        assert_eq!(
            focus_sources(Some(ProcessId(1019)), ProcessId(999)),
            vec![
                FocusSource::FrontmostApplication(ProcessId(1019)),
                FocusSource::SystemWideApplication,
            ]
        );
        assert_eq!(
            focus_sources(None, ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "without an AppKit frontmost application only the documented query remains"
        );
        assert_eq!(
            focus_sources(Some(ProcessId(999)), ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "Spool's own auxiliary windows must never name the focused window"
        );
        assert_eq!(
            focus_sources(Some(ProcessId(0)), ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "a dead pid is not a usable source"
        );
    }

    #[test]
    fn capabilities_prefer_buttons_and_fall_back_to_settable_window_attributes() {
        let available = ControlAvailability::available();
        let disabled = ControlAvailability::disabled();
        let missing = ControlAvailability::missing();

        // Buttons win even when the window attribute is settable.
        assert_eq!(
            resolve_control_capabilities(available, disabled, disabled, true, true, false),
            StandInControlCapabilities {
                close: available,
                minimize: disabled,
                fullscreen: disabled,
                is_full_screen: false,
            }
        );

        // No button element: a settable AXMinimized / AXFullScreen still makes
        // the action available.
        assert_eq!(
            resolve_control_capabilities(available, missing, missing, true, true, true),
            StandInControlCapabilities {
                close: available,
                minimize: available,
                fullscreen: available,
                is_full_screen: true,
            }
        );

        // Nothing settable and no element: the control is missing (hidden),
        // not disabled.
        assert_eq!(
            resolve_control_capabilities(available, missing, missing, false, false, false),
            StandInControlCapabilities {
                close: available,
                minimize: missing,
                fullscreen: missing,
                is_full_screen: false,
            }
        );
    }

    #[test]
    fn messaging_timeout_is_fixed_at_500ms_and_cannot_complete_maps_to_timeout() {
        assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
        assert_eq!(
            ax_error(AXError::CannotComplete, "AXWindows"),
            ReadError::Timeout("AXWindows".into())
        );
        assert_eq!(
            ax_error(AXError::APIDisabled, "AXWindows"),
            ReadError::AccessibilityDenied
        );
        assert_eq!(
            ax_error(AXError::Failure, "AXWindows"),
            ReadError::Platform(format!(
                "AXWindows failed with AXError({})",
                AXError::Failure.0
            ))
        );
    }

    /// A scripted confirmation window: it allows `waits` poll intervals before
    /// it elapses, so the decision under test never sleeps.
    struct ScriptedWindow {
        waits: usize,
    }

    impl ConfirmationWindow for ScriptedWindow {
        fn expired(&self) -> bool {
            self.waits == 0
        }

        fn wait(&mut self) {
            self.waits -= 1;
        }
    }

    /// The write is the default path: a write whose fact arrives must never
    /// press the title-bar button.
    #[test]
    fn a_confirmed_write_never_presses_the_button() {
        let presses = Cell::new(0);
        let result = finish_control_write_first(
            || Ok(()),
            || true,
            &mut ScriptedWindow { waits: 0 },
            || {
                presses.set(presses.get() + 1);
                ControlButtonAttempt::Pressed
            },
            "AXMinimized did not take effect",
        );

        assert!(result.is_ok());
        assert_eq!(presses.get(), 0, "a confirmed write must not press");
    }

    /// A write accepted but never reflected inside its bounded window is the
    /// one case the button fallback exists for: it is pressed exactly once.
    #[test]
    fn an_unconfirmed_write_presses_the_button_once() {
        let presses = Cell::new(0);
        let result = finish_control_write_first(
            || Ok(()),
            || false,
            &mut ScriptedWindow { waits: 1 },
            || {
                presses.set(presses.get() + 1);
                ControlButtonAttempt::Pressed
            },
            "AXMinimized did not take effect",
        );

        assert!(result.is_ok());
        assert_eq!(presses.get(), 1);
    }

    /// A refused write still offers the button; a working button makes the
    /// control succeed, and the refused write is not the reported failure.
    #[test]
    fn a_rejected_write_falls_back_to_the_button() {
        let result = finish_control_write_first(
            || Err(WindowWriteError::Platform("AXMinimized failed".into())),
            || panic!("a refused write has no fact to confirm"),
            &mut ScriptedWindow { waits: 0 },
            || ControlButtonAttempt::Pressed,
            "AXMinimized did not take effect",
        );

        assert!(result.is_ok());
    }

    /// A button that times out is the terminal failure: it is pressed once,
    /// its reason is reported, and no further attempt is made.
    #[test]
    fn a_timed_out_button_is_reported_without_retrying() {
        let presses = Cell::new(0);
        let error = finish_control_write_first(
            || Ok(()),
            || false,
            &mut ScriptedWindow { waits: 0 },
            || {
                presses.set(presses.get() + 1);
                ControlButtonAttempt::Refused(WindowWriteError::Platform(
                    "AXPress timed out".into(),
                ))
            },
            "AXMinimized did not take effect",
        )
        .unwrap_err();

        assert_eq!(presses.get(), 1);
        assert_eq!(
            error,
            WindowWriteError::Platform("AXMinimized did not take effect; AXPress timed out".into())
        );
    }

    /// The three failure classes stay distinguishable: a refused write and an
    /// accepted-but-unconfirmed write each keep their own stage in the message
    /// when the button is unusable.
    #[test]
    fn a_failed_button_keeps_the_write_stage_in_the_diagnostic() {
        assert_eq!(
            merge_rejected_write(
                WindowWriteError::Platform("AXMinimized failed".into()),
                ControlButtonAttempt::Unavailable("AXMinimizeButton is disabled".into()),
            )
            .unwrap_err(),
            WindowWriteError::Platform("AXMinimized failed; AXMinimizeButton is disabled".into())
        );
        assert_eq!(
            merge_unconfirmed_write(
                "AXFullScreen did not take effect",
                ControlButtonAttempt::Unavailable(
                    "window exposes no pressable AXFullScreenButton".into()
                ),
            )
            .unwrap_err(),
            WindowWriteError::Platform(
                "AXFullScreen did not take effect; window exposes no pressable AXFullScreenButton"
                    .into()
            )
        );
    }

    /// A denied write keeps its variant even when the button also fails: a
    /// permission denial must never be flattened into a platform message.
    #[test]
    fn a_denied_write_keeps_its_variant() {
        let error = finish_control_write_first(
            || Err(WindowWriteError::AccessibilityDenied),
            || false,
            &mut ScriptedWindow { waits: 0 },
            || ControlButtonAttempt::Refused(WindowWriteError::AccessibilityDenied),
            "AXMinimized did not take effect",
        )
        .unwrap_err();

        assert_eq!(error, WindowWriteError::AccessibilityDenied);
    }

    /// The confirmation reads once immediately and once per poll interval; it
    /// stops as soon as the fact arrives and never runs past the window.
    #[test]
    fn the_confirmation_window_is_bounded_and_stops_on_the_fact() {
        let reads = Cell::new(0);
        let mut late = ScriptedWindow { waits: 2 };
        assert!(!await_fact(&mut late, || {
            reads.set(reads.get() + 1);
            false
        }));
        assert_eq!(reads.get(), 3, "one read plus one per wait, then stop");

        let reads = Cell::new(0);
        let mut arrives = ScriptedWindow { waits: 5 };
        assert!(await_fact(&mut arrives, || {
            reads.set(reads.get() + 1);
            reads.get() == 2
        }));
        assert_eq!(reads.get(), 2, "the fact stops the window immediately");
    }

    /// The bounds themselves are the contract: the minimize window is 200 ms,
    /// full screen is longer, and the button press uses 75 ms rather than the
    /// ordinary 500 ms read ceiling.
    #[test]
    fn control_confirmation_windows_and_button_timeout_are_bounded() {
        assert_eq!(MINIMIZE_CONFIRM_TIMEOUT, Duration::from_millis(200));
        assert_eq!(FULLSCREEN_CONFIRM_TIMEOUT, Duration::from_millis(500));
        assert!(FULLSCREEN_CONFIRM_TIMEOUT > MINIMIZE_CONFIRM_TIMEOUT);
        assert_eq!(CONTROL_CONFIRM_POLL_INTERVAL, Duration::from_millis(5));
        assert_eq!(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, 0.075);
        assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
    }

    /// A disabled or absent button is never pressed; the reason names why.
    #[test]
    fn an_unusable_button_is_never_pressed() {
        for availability in [
            ControlAvailability::disabled(),
            ControlAvailability::missing(),
        ] {
            let expected = if availability.available {
                "AXMinimizeButton is disabled"
            } else {
                "window exposes no pressable AXMinimizeButton"
            };
            let presses = Cell::new(0);
            let attempt = resolve_button_attempt("AXMinimizeButton", Ok(availability), || {
                presses.set(presses.get() + 1);
                Ok(())
            });
            match &attempt {
                ControlButtonAttempt::Unavailable(reason) => assert_eq!(reason, expected),
                other => panic!("expected an unavailable button, got {other:?}"),
            }
            assert_eq!(presses.get(), 0, "an unusable button must not be pressed");
        }
    }

    /// An unreadable button probe is treated as unavailable, not fatal.
    #[test]
    fn an_unreadable_button_probe_is_unavailable() {
        let attempt = resolve_button_attempt(
            "AXMinimizeButton",
            Err("AX button actions timed out".into()),
            || panic!("an unreadable button must not be pressed"),
        );
        match &attempt {
            ControlButtonAttempt::Unavailable(reason) => assert_eq!(
                reason,
                "AXMinimizeButton could not be read: AX button actions timed out"
            ),
            other => panic!("expected an unavailable button, got {other:?}"),
        }
    }

    /// A missing full-screen button with an unsettable attribute must report
    /// both facts rather than a bare press error.
    #[test]
    fn a_missing_fullscreen_button_and_an_unsettable_attribute_name_both() {
        let attempt = resolve_button_attempt(
            "AXFullScreenButton",
            Ok(ControlAvailability::missing()),
            || panic!("a missing button must not be pressed"),
        );
        assert_eq!(
            merge_rejected_write(
                WindowWriteError::Platform("AXFullScreen is not settable".into()),
                attempt,
            )
            .unwrap_err(),
            WindowWriteError::Platform(
                "AXFullScreen is not settable; window exposes no pressable AXFullScreenButton"
                    .into()
            )
        );
    }

    /// The single-window fallback only answers for the requested window, and
    /// only from the attributes it is given, in order.
    #[test]
    fn the_single_window_fallback_matches_only_the_requested_window() {
        let identity =
            |window_id: &WindowId| -> Result<Option<WindowId>, ReadError> { Ok(Some(*window_id)) };

        // The focused window is a different one; the main window is the target.
        assert_eq!(
            first_matching_candidate(
                [Ok(Some(WindowId(2))), Ok(Some(WindowId(1)))],
                identity,
                WindowId(1),
            ),
            Ok(Some(WindowId(1))),
            "a candidate that is not the requested window must not be accepted"
        );

        // Neither attribute names the target: no match, not a wrong element.
        assert_eq!(
            first_matching_candidate(
                [Ok(Some(WindowId(2))), Ok(Some(WindowId(3)))],
                identity,
                WindowId(1),
            ),
            Ok(None)
        );

        // No focused window at all still leaves the main window to try.
        assert_eq!(
            first_matching_candidate([Ok(None), Ok(Some(WindowId(1)))], identity, WindowId(1)),
            Ok(Some(WindowId(1)))
        );

        // An unreadable focused attribute must not hide a readable main window.
        assert_eq!(
            first_matching_candidate(
                [
                    Err(ReadError::Timeout("AXFocusedWindow".into())),
                    Ok(Some(WindowId(1))),
                ],
                identity,
                WindowId(1),
            ),
            Ok(Some(WindowId(1)))
        );
    }

    /// A failed read is not proof the window is absent: with no candidate left
    /// to match, the read error is the answer ADR-0032 wants.
    #[test]
    fn the_single_window_fallback_surfaces_a_read_failure_when_nothing_matches() {
        assert_eq!(
            first_matching_candidate(
                [
                    Err(ReadError::Timeout("AXFocusedWindow".into())),
                    Ok(Some(WindowId(2))),
                ],
                |window_id: &WindowId| Ok(Some(*window_id)),
                WindowId(1),
            ),
            Err(ReadError::Timeout("AXFocusedWindow".into()))
        );
        assert_eq!(
            first_matching_candidate(
                [Ok::<_, ReadError>(None), Ok(None)],
                |window_id: &WindowId| Ok(Some(*window_id)),
                WindowId(1),
            ),
            Ok(None)
        );
    }

    // -----------------------------------------------------------------------
    // Size-limit attribute availability
    // -----------------------------------------------------------------------

    use super::{
        AttributeAvailability, AttributeAvailabilityCache, AttributeRead,
        combine_window_limits_availability,
    };

    /// `AXMinSize` / `AXMaxSize` answer -25205 on every macOS 27 window, so the
    /// process must pay for that discovery once, not once per window per
    /// snapshot generation.
    #[test]
    fn an_unsupported_size_attribute_is_probed_once_per_process() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let mut read = || -> AttributeRead<f64> {
            probes.set(probes.get() + 1);
            AttributeRead::Unsupported
        };

        for _ in 0..8 {
            assert_eq!(cache.read(&mut read), Ok(None));
        }

        assert_eq!(
            probes.get(),
            1,
            "only the first read may reach Accessibility"
        );
        assert_eq!(cache.state(), AttributeAvailability::Unsupported);
    }

    /// -25212 (`kAXErrorNoValue`) means the attribute exists and has no value
    /// on this window. It must not disable later windows: `AXIdentifier` is
    /// exactly this case, where some applications answer and some do not.
    #[test]
    fn a_no_value_answer_keeps_the_attribute_available_for_later_windows() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let values = [None, Some("TerminalWindowRestoration")];
        let mut read = || {
            let value = values[probes.get().min(values.len() - 1)];
            probes.set(probes.get() + 1);
            AttributeRead::Read(value.map(str::to_string))
        };

        assert_eq!(cache.read(&mut read), Ok(None));
        assert_eq!(
            cache.read(&mut read),
            Ok(Some("TerminalWindowRestoration".into()))
        );

        assert_eq!(
            probes.get(),
            2,
            "a no-value answer is not a missing attribute"
        );
        assert_eq!(cache.state(), AttributeAvailability::Available);
    }

    /// A timeout or a denied read says nothing about support; the next read
    /// must probe again instead of silently returning `None` forever.
    #[test]
    fn an_unreadable_probe_leaves_the_attribute_unknown() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let mut read = || {
            probes.set(probes.get() + 1);
            if probes.get() == 1 {
                AttributeRead::Failed(ReadError::Timeout("AXMinSize".into()))
            } else {
                AttributeRead::Read(Some(320.0))
            }
        };

        assert_eq!(
            cache.read(&mut read),
            Err(ReadError::Timeout("AXMinSize".into()))
        );
        assert_eq!(cache.state(), AttributeAvailability::Unknown);
        assert_eq!(cache.read(&mut read), Ok(Some(320.0)));
        assert_eq!(probes.get(), 2, "the retry must reach Accessibility");
    }

    /// Facts read from a window that cannot answer keep `WindowLimits` fully
    /// unknown; no panic and no invented bound. SkyLight-supplied limits keep
    /// their values through the conservative merge.
    #[test]
    fn unreadable_size_facts_leave_limits_unknown_without_panicking() {
        let facts = AXWindowFacts::default();
        let mut limits = WindowLimits::unknown();
        apply_attribute_limits(&mut limits, &facts);
        assert_eq!(limits, WindowLimits::unknown());
        assert!(limits.any_unknown());

        let skylight = WindowLimits::from_sizes(
            Some(spool_domain::Size::new(320.0, 200.0)),
            Some(spool_domain::Size::new(5_000.0, 4_000.0)),
        );
        let mut merged = skylight;
        apply_attribute_limits(&mut merged, &facts);
        assert_eq!(
            merged, skylight,
            "an absent AX attribute must not erase the WindowServer bound"
        );
    }

    /// Both attributes have to conclude unsupported before the source is
    /// SkyLight-only; one supported attribute still makes Accessibility a
    /// source, and one pending probe leaves the answer unknown.
    #[test]
    fn window_limits_availability_needs_both_attributes_to_conclude() {
        use AttributeAvailability::{Available, Unknown, Unsupported};
        use spool_domain::WindowLimitsAvailability::{Accessibility, WindowServerOnly};

        assert_eq!(
            combine_window_limits_availability(Unsupported, Unsupported),
            WindowServerOnly
        );
        assert_eq!(
            combine_window_limits_availability(Unsupported, Available),
            Accessibility
        );
        assert_eq!(
            combine_window_limits_availability(Available, Available),
            Accessibility
        );
        assert_eq!(
            combine_window_limits_availability(Unsupported, Unknown),
            spool_domain::WindowLimitsAvailability::Unknown
        );
        assert_eq!(
            combine_window_limits_availability(Unknown, Unknown),
            spool_domain::WindowLimitsAvailability::Unknown
        );
    }
}
