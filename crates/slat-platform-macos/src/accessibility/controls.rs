use super::attributes::{
    ax_error, boolean_attribute, copy_attribute, is_attribute_settable, perform_action,
    set_attribute,
};
use super::element::{CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, MESSAGING_TIMEOUT_SECONDS};
use super::window::locate_window;
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSSize};
use slat_platform_api::legacy::{
    ControlAvailability, ProcessId, ReadError, StandInControlCapabilities, WindowControlState,
    WindowId, WindowWriteError,
};
use std::ptr::{self, NonNull};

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
pub(super) fn resolve_control_capabilities(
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

pub(crate) fn set_position(
    element: &AXUIElement,
    name: &str,
    origin: slat_platform_api::legacy::Point,
) -> Result<(), WindowWriteError> {
    let mut point = NSPoint::new(origin.x, origin.y);
    let value = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut point).cast()) }
        .ok_or_else(|| WindowWriteError::Platform("AXPosition could not be encoded".into()))?;
    set_attribute(element, name, value.into())
}

pub(crate) fn set_size(
    element: &AXUIElement,
    name: &str,
    size: slat_platform_api::legacy::Size,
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
pub(super) enum ControlButtonAttempt {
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
pub(super) fn resolve_button_attempt(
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

/// Bound every Accessibility call a control makes on a window element.
///
/// Elements are created per call, so this ceiling does not leak into later
/// readers. It keeps a control write or confirmation from inheriting the
/// ordinary 500 ms read timeout.
fn bound_control_messaging_timeout(element: &AXUIElement) {
    unsafe {
        let _ = element.set_messaging_timeout(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS);
    }
}

/// Issue the minimize request.
///
/// This does not wait for the Dock animation or read the fact back: the engine
/// confirms on a later generation and presses the button only if the fact
/// never arrives. Waiting here is what froze the pointer path for 200 ms and
/// then misread the in-flight animation as a failure.
pub(crate) fn write_minimize(window: &AXUIElement) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    set_boolean(window, "AXMinimized", true)
}

/// Issue the native full-screen request.
///
/// Like [`write_minimize`], success only means the write was accepted; the
/// system transition and its fact are confirmed by the caller on a later
/// engine-loop generation.
pub(crate) fn write_fullscreen(window: &AXUIElement) -> Result<(), WindowWriteError> {
    write_fullscreen_state(window, true)
}

/// Issue the native full-screen exit request.
pub(crate) fn write_exit_fullscreen(window: &AXUIElement) -> Result<(), WindowWriteError> {
    write_fullscreen_state(window, false)
}

/// Set the `AXFullScreen` attribute when the element exposes it as settable.
fn write_fullscreen_state(window: &AXUIElement, target: bool) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    match is_attribute_settable(window, "AXFullScreen") {
        Ok(true) => set_boolean(window, "AXFullScreen", target),
        Ok(false) => Err(WindowWriteError::Platform(
            "AXFullScreen is not settable".into(),
        )),
        Err(error) => Err(map_read_error(error)),
    }
}

/// Press a control's title-bar button and flatten the attempt into the
/// `Result` the writer port reports, so the engine can diagnose which stage
/// failed.
pub(crate) fn press_control_result(
    window: &AXUIElement,
    attribute: &str,
) -> Result<(), WindowWriteError> {
    control_attempt_result(press_window_control(window, attribute))
}

/// Pure half of [`press_control_result`].
pub(super) fn control_attempt_result(
    attempt: ControlButtonAttempt,
) -> Result<(), WindowWriteError> {
    match attempt {
        ControlButtonAttempt::Pressed => Ok(()),
        ControlButtonAttempt::Unavailable(reason) => Err(WindowWriteError::Platform(reason)),
        ControlButtonAttempt::Refused(error) => Err(error),
    }
}

/// The window's current minimized / full-screen facts for confirming a
/// dispatched control action.
///
/// The element is located fresh: entering full screen changes its identity,
/// and the write that started the action is what invalidated the snapshot, so
/// a retained fact would be the wrong source.
pub(crate) fn control_state(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<WindowControlState>, ReadError> {
    let Some(window) = locate_window(pid, window_id)? else {
        return Ok(None);
    };
    bound_control_messaging_timeout(&window);
    Ok(Some(WindowControlState {
        is_minimized: boolean_attribute(&window, "AXMinimized")?.unwrap_or(false),
        is_full_screen: boolean_attribute(&window, "AXFullScreen")?.unwrap_or(false),
    }))
}

fn map_read_error(error: ReadError) -> WindowWriteError {
    match error {
        ReadError::AccessibilityDenied => WindowWriteError::AccessibilityDenied,
        other => WindowWriteError::Platform(other.to_string()),
    }
}
