use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSSize};
use spool_domain::{
    ControlAvailability, LiveWindow, ProcessId, ReadError, Rect, StandInControlCapabilities,
    Window, WindowId, WindowLimits, WindowWriteError,
};
use std::ptr::{self, NonNull};
use std::sync::Mutex;

const MESSAGING_TIMEOUT_SECONDS: f32 = 0.5;
static ENHANCED_UI_WRITE_LOCK: Mutex<()> = Mutex::new(());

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
    let application = unsafe { AXUIElement::new_application(pid.0) };
    unsafe {
        let _ = application.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
    }
    let Some(windows) = copy_attribute(&application, "AXWindows")? else {
        return Ok(None);
    };
    let Ok(windows) = windows.downcast::<CFArray>() else {
        return Err(ReadError::Platform("AXWindows was not an array".into()));
    };
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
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

pub(crate) fn read_facts(element: &AXUIElement) -> Result<AXWindowFacts, ReadError> {
    let min_size = size_attribute(element, "AXMinSize")?;
    let max_size = size_attribute(element, "AXMaxSize")?;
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
    let Some(value) = copy_attribute(window, attribute)? else {
        return Ok(ControlAvailability::missing());
    };
    let Ok(button) = value.downcast::<AXUIElement>() else {
        return Ok(ControlAvailability::missing());
    };
    unsafe {
        let _ = button.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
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
        let _ = button.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
    }
    perform_action(&button, "AXPress")
}

/// Enter native full screen.
///
/// `AXFullScreenButton` is the documented path and is tried first. Some
/// applications expose only a settable `AXFullScreen` window attribute, so
/// that write is the best-effort fallback; it is never attempted when the
/// attribute is not settable. When both fail, the button's error stays primary
/// and the attribute's error is appended, the same shape `minimize` uses.
pub(crate) fn enter_fullscreen(window: &AXUIElement) -> Result<(), WindowWriteError> {
    let Err(primary) = press_window_button(window, "AXFullScreenButton") else {
        return Ok(());
    };
    let settable = match is_attribute_settable(window, "AXFullScreen") {
        Ok(settable) => settable,
        Err(error) => return Err(merge_platform_error(primary, error.to_string())),
    };
    if !settable {
        return Err(primary);
    }
    match set_boolean(window, "AXFullScreen", true) {
        Ok(()) => Ok(()),
        Err(fallback) => Err(merge_platform_error(primary, fallback.to_string())),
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
    let attribute = CFString::from_str(name);
    let mut raw: *const CFType = ptr::null();
    let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw)) };
    match error {
        AXError::Success => NonNull::new(raw as *mut CFType)
            .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
            .map(Some)
            .ok_or_else(|| ReadError::Platform(format!("AX attribute {name} returned null"))),
        AXError::NoValue | AXError::AttributeUnsupported => Ok(None),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout(format!("AX attribute {name}"))),
        other => Err(ax_error(other, name)),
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
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    let value = value
        .downcast::<AXValue>()
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not an AXValue")))?;
    let mut size = NSSize::new(0.0, 0.0);
    if unsafe { value.value(AXValueType::CGSize, NonNull::from(&mut size).cast()) } {
        Ok(Some(spool_domain::Size::new(size.width, size.height)))
    } else {
        Err(ReadError::Platform(format!(
            "AX attribute {name} could not decode a size"
        )))
    }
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
        ControlAvailability, FocusSource, MESSAGING_TIMEOUT_SECONDS, StandInControlCapabilities,
        ax_error, focus_sources, resolve_control_capabilities,
    };
    use objc2_application_services::AXError;
    use spool_domain::{ProcessId, ReadError};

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
}
