use super::readback::order_by_x;
use crate::accessibility;
use crate::cg;
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType};
use slat_platform_api::legacy::{ProcessId, ReadError};
use std::ptr::NonNull;

const MAX_AX_DEPTH: usize = 12;

/// The WindowManager process owns the Mission Control Space controls.
pub(super) fn window_manager_pid() -> Option<ProcessId> {
    cg::enumerate_all().ok()?.into_iter().find_map(|window| {
        (window.app_name.as_deref() == Some("WindowManager")).then_some(window.pid)
    })
}

pub(super) fn root_element(pid: ProcessId) -> CFRetained<AXUIElement> {
    accessibility::application_element(pid)
}

pub(super) fn find_element(
    root: &AXUIElement,
    role: &str,
    identifier: &str,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    find_in(root, role, identifier, 0)
}

fn find_in(
    element: &AXUIElement,
    role: &str,
    identifier: &str,
    depth: usize,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    let matches_role = accessibility::string_attribute(element, "AXRole")
        .ok()
        .flatten()
        .as_deref()
        == Some(role);
    let matches_identifier = accessibility::string_attribute(element, "AXIdentifier")
        .ok()
        .flatten()
        .as_deref()
        == Some(identifier);
    if matches_role && matches_identifier {
        let copy = unsafe { CFRetained::retain(NonNull::from(element)) };
        return Ok(Some(copy));
    }
    if depth >= MAX_AX_DEPTH {
        return Ok(None);
    }
    for child in children(element)? {
        if let Some(found) = find_in(&child, role, identifier, depth + 1)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

pub(super) fn children(element: &AXUIElement) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    let Some(value) = accessibility::copy_attribute(element, "AXChildren")? else {
        return Ok(Vec::new());
    };
    let array = value
        .downcast::<CFArray>()
        .map_err(|_| ReadError::Platform("AXChildren was not an array".into()))?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    let mut output = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        let Some(value) = array.get(index) else {
            continue;
        };
        if let Ok(child) = value.downcast::<AXUIElement>() {
            output.push(child);
        }
    }
    Ok(output)
}

/// The Mission Control list's buttons ordered left to right.
pub(super) fn list_buttons(list: &AXUIElement) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    let mut raw = Vec::new();
    for child in children(list)? {
        let is_button = accessibility::string_attribute(&child, "AXRole")
            .ok()
            .flatten()
            .as_deref()
            == Some("AXButton");
        if !is_button {
            continue;
        }
        let x = accessibility::element_frame(&child)
            .map(|frame| frame.origin.x)
            .unwrap_or(0.0);
        raw.push((x, child));
    }
    let xs = raw.iter().map(|(x, _)| *x).collect::<Vec<_>>();
    let order = order_by_x(&xs);
    let mut slots: Vec<Option<CFRetained<AXUIElement>>> =
        raw.into_iter().map(|(_, child)| Some(child)).collect();
    Ok(order
        .into_iter()
        .filter_map(|index| slots.get_mut(index).and_then(Option::take))
        .collect())
}

pub(super) fn supports_action(element: &AXUIElement, action: &str) -> bool {
    let mut raw: *const CFArray = std::ptr::null();
    let error = unsafe { element.copy_action_names(NonNull::from(&mut raw)) };
    if error != objc2_application_services::AXError::Success {
        return false;
    }
    let Some(pointer) = NonNull::new(raw as *mut CFArray) else {
        return false;
    };
    let names = unsafe { CFRetained::from_raw(pointer) };
    let names = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(names) };
    for index in 0..names.len() {
        let Some(name) = names.get(index) else {
            continue;
        };
        if let Ok(name) = name.downcast::<CFString>()
            && name.to_string() == action
        {
            return true;
        }
    }
    false
}
