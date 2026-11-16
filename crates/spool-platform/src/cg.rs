use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName,
    kCGWindowOwnerPID, kCGWindowSharingState,
};
use spool_domain::{
    Point, ProcessId, ReadError, Rect, Window, WindowId, WindowLayer, WindowSnapshot,
    contains_point,
};
use std::ptr::NonNull;

pub(crate) fn screen_capture_granted() -> bool {
    CGPreflightScreenCaptureAccess()
}

pub(crate) fn enumerate_all() -> Result<Vec<Window>, ReadError> {
    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionAll, 0)
        .ok_or_else(|| ReadError::Unavailable("CoreGraphics window list".into()))?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(list) };
    let mut windows = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        let Some(entry) = array.get(index) else {
            continue;
        };
        let Ok(dictionary) = entry.downcast::<CFDictionary>() else {
            continue;
        };
        let dictionary =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dictionary) };
        if let Some(window) = decode_window(&dictionary) {
            windows.push(window);
        }
    }
    Ok(windows)
}

pub(crate) fn window_by_id(id: WindowId) -> Result<Option<Window>, ReadError> {
    Ok(enumerate_all()?.into_iter().find(|window| window.id == id))
}

pub(crate) fn window_ids_at(point: Point) -> Result<Vec<WindowId>, ReadError> {
    Ok(enumerate_all()?
        .into_iter()
        .filter(|window| {
            window
                .cg_bounds
                .is_some_and(|bounds| contains_point(bounds, point))
        })
        .map(|window| window.id)
        .collect())
}

fn decode_window(dictionary: &CFDictionary<CFString, CFType>) -> Option<Window> {
    let id = number(dictionary, unsafe { kCGWindowNumber })? as i64;
    let pid = number(dictionary, unsafe { kCGWindowOwnerPID }).unwrap_or(0.0) as i32;
    let raw_layer = number(dictionary, unsafe { kCGWindowLayer }).unwrap_or(0.0) as i32;
    let alpha = number(dictionary, unsafe { kCGWindowAlpha }).unwrap_or(1.0);
    let sharing_state = number(dictionary, unsafe { kCGWindowSharingState }).unwrap_or(0.0) as i32;
    let is_on_screen = boolean(dictionary, unsafe { kCGWindowIsOnscreen }).unwrap_or(false);
    let app_name = string(dictionary, unsafe { kCGWindowOwnerName });
    let cg_bounds = bounds(dictionary);
    Some(Window {
        id: WindowId(id as u32),
        pid: ProcessId(pid),
        app_name,
        layer: WindowLayer::from_raw(raw_layer),
        is_on_screen,
        snapshot: Some(WindowSnapshot {
            alpha,
            sharing_state,
            raw_layer,
        }),
        cg_bounds,
    })
}

fn number(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<f64> {
    let value = dictionary.get(key)?;
    value.downcast::<CFNumber>().ok()?.as_f64()
}

fn string(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<String> {
    let value = dictionary.get(key)?;
    value
        .downcast::<CFString>()
        .ok()
        .map(|value| value.to_string())
}

fn boolean(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<bool> {
    let value = dictionary.get(key)?;
    if let Ok(value) = value.clone().downcast::<CFBoolean>() {
        return Some(value.value());
    }
    value
        .downcast::<CFNumber>()
        .ok()?
        .as_i64()
        .map(|value| value != 0)
}

fn bounds(dictionary: &CFDictionary<CFString, CFType>) -> Option<Rect> {
    let value = dictionary.get(unsafe { kCGWindowBounds })?;
    let raw = value.downcast::<CFDictionary>().ok()?;
    let bounds = unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(raw) };
    let x = number(&bounds, &CFString::from_static_str("X"))?;
    let y = number(&bounds, &CFString::from_static_str("Y"))?;
    let width = number(&bounds, &CFString::from_static_str("Width"))?;
    let height = number(&bounds, &CFString::from_static_str("Height"))?;
    Some(Rect::new(x, y, width, height))
}

#[allow(dead_code)]
fn retained_from_created_pointer(pointer: *mut CFArray) -> Option<CFRetained<CFArray>> {
    NonNull::new(pointer).map(|pointer| unsafe { CFRetained::from_raw(pointer) })
}
