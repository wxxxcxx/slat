use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName,
    kCGWindowOwnerPID, kCGWindowSharingState,
};
use spool_domain::{ProcessId, ReadError, Rect, Window, WindowId, WindowLayer, WindowSnapshot};
use std::ptr::NonNull;

pub(crate) fn screen_capture_granted() -> bool {
    CGPreflightScreenCaptureAccess()
}

pub(crate) fn enumerate_all() -> Result<Vec<Window>, ReadError> {
    enumerate(CGWindowListOption::OptionAll, false)
}

/// The WindowServer's on-screen windows, front to back.
///
/// Only `OptionOnScreenOnly` guarantees the stacking order. `OptionAll` also
/// returns off-screen windows, and the on-screen ones are not kept in front to
/// back order among them: an on-screen window routinely appears before one that
/// is actually in front of it. A pointer hit test reads the order as "what is
/// above what", so it must use this enumeration rather than filtering
/// [`enumerate_all`].
pub(crate) fn enumerate_on_screen() -> Result<Vec<Window>, ReadError> {
    enumerate(CGWindowListOption::OptionOnScreenOnly, true)
}

fn enumerate(option: CGWindowListOption, on_screen_only: bool) -> Result<Vec<Window>, ReadError> {
    let list = CGWindowListCopyWindowInfo(option, 0)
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
        if let Some(mut window) = decode_window(&dictionary) {
            if on_screen_only {
                // Membership in the list is the on-screen fact. Do not depend
                // on each dictionary carrying `kCGWindowIsOnscreen`: a missing
                // key would filter out every window and refuse every press.
                window.is_on_screen = true;
            }
            windows.push(window);
        }
    }
    Ok(windows)
}

pub(crate) fn window_by_id(id: WindowId) -> Result<Option<Window>, ReadError> {
    Ok(enumerate_all()?.into_iter().find(|window| window.id == id))
}

/// One window's WindowServer record, without enumerating the session.
///
/// [`window_by_id`] filters a whole `OptionAll` list, which costs 10-30 ms on
/// the reference host. `OptionIncludingWindow` asks for the one record
/// directly. Callers on a latency-critical path (the appeared-window fast
/// path) use this; everything else keeps the simple scan.
pub(crate) fn window_record(id: WindowId) -> Result<Option<Window>, ReadError> {
    let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, id.0)
        .ok_or_else(|| ReadError::Unavailable("CoreGraphics window list".into()))?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(list) };
    for index in 0..array.len() {
        let Some(entry) = array.get(index) else {
            continue;
        };
        let Ok(dictionary) = entry.downcast::<CFDictionary>() else {
            continue;
        };
        let dictionary =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dictionary) };
        if let Some(window) = decode_window(&dictionary)
            && window.id == id
        {
            return Ok(Some(window));
        }
    }
    Ok(None)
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
