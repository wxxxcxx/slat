use super::element::bounded_messaging_timeout;
use super::limits::{AttributeRead, apply_attribute_read};
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSSize};
use slat_platform_api::legacy::{ReadError, Rect, Size, WindowId, WindowWriteError};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::time::Duration;

unsafe extern "C" {
    fn _AXUIElementGetWindow(element: &AXUIElement, window_id: *mut u32) -> AXError;
    fn CFHash(value: *const c_void) -> usize;
}

/// Transient token of a window's direct child `AXTabGroup`.
///
/// Native tabs attach exactly one `AXTabGroup` as a direct child of the
/// window's `AXChildren`. Reading more than one (or none) is ambiguous and
/// yields `None`; a failed read (`-25202` when the tab bar collapsed, for
/// example) is also `None`, never an error that aborts fact collection.
pub(crate) fn direct_tab_group_hash(element: &AXUIElement) -> Option<u64> {
    let children = copy_attribute(element, "AXChildren").ok().flatten()?;
    let children = children.downcast::<CFArray>().ok()?;
    let children = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(children) };
    let mut hash = None;
    for index in 0..children.len() {
        let Some(child) = children.get(index) else {
            continue;
        };
        let Ok(child) = child.downcast::<AXUIElement>() else {
            continue;
        };
        let is_tab_group =
            string_attribute(&child, "AXRole").ok().flatten().as_deref() == Some("AXTabGroup");
        if !is_tab_group {
            continue;
        }
        if hash.is_some() {
            return None;
        }
        hash = Some(unsafe { CFHash((&*child as *const AXUIElement).cast()) } as u64);
    }
    hash
}

pub(crate) fn perform_action(element: &AXUIElement, action: &str) -> Result<(), WindowWriteError> {
    let error = unsafe { element.perform_action(&CFString::from_str(action)) };
    write_result(error, action)
}

pub(super) fn set_attribute(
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

pub(super) fn is_attribute_settable(element: &AXUIElement, name: &str) -> Result<bool, ReadError> {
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

pub(super) fn boolean_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<bool>, ReadError> {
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
pub(super) fn size_attribute_outcome(element: &AXUIElement, name: &str) -> AttributeRead<Size> {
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
        AttributeRead::Read(Some(Size::new(size.width, size.height)))
    } else {
        AttributeRead::Failed(ReadError::Platform(format!(
            "AX attribute {name} could not decode a size"
        )))
    }
}

pub(crate) fn string_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<String>, ReadError> {
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    value
        .downcast::<CFString>()
        .map(|value| Some(value.to_string()))
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not a string")))
}

pub(super) fn size_attribute(element: &AXUIElement, name: &str) -> Result<Option<Size>, ReadError> {
    // The frame reads `AXSize`, which is supported everywhere; mapping an
    // unsupported answer to `None` keeps its historical shape.
    apply_attribute_read(size_attribute_outcome(element, name))
}

pub(crate) fn frame(element: &AXUIElement) -> Option<Rect> {
    let position = point_attribute(element, "AXPosition").ok().flatten()?;
    let size = size_attribute(element, "AXSize").ok().flatten()?;
    Some(Rect::new(position.x, position.y, size.width, size.height))
}

pub(super) fn point_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<NSPoint>, ReadError> {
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

/// [`window_id_of`] within a capture budget.
pub(crate) fn window_id_within(
    element: &AXUIElement,
    timeout: Duration,
) -> Result<Option<WindowId>, ReadError> {
    unsafe {
        let _ = element.set_messaging_timeout(bounded_messaging_timeout(timeout));
    }
    window_id_of(element)
}

pub(super) fn ax_error(error: AXError, operation: &str) -> ReadError {
    if error == AXError::APIDisabled {
        ReadError::AccessibilityDenied
    } else if error == AXError::CannotComplete {
        ReadError::Timeout(operation.into())
    } else {
        ReadError::Platform(format!("{operation} failed with AXError({})", error.0))
    }
}
