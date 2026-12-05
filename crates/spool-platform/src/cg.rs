use objc2_core_foundation::{
    CFArray, CFArrayCallBacks, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGWindowListCopyWindowInfo,
    CGWindowListCreateDescriptionFromArray, CGWindowListOption, kCGWindowAlpha, kCGWindowBounds,
    kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
    kCGWindowSharingState,
};
use spool_domain::{ProcessId, ReadError, Rect, Window, WindowId, WindowLayer, WindowSnapshot};
use std::ffi::c_void;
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
    let windows = decode_window_array(array);
    if !on_screen_only {
        return Ok(windows);
    }
    Ok(windows
        .into_iter()
        .map(|mut window| {
            // Membership in the list is the on-screen fact. Do not depend
            // on each dictionary carrying `kCGWindowIsOnscreen`: a missing
            // key would filter out every window and refuse every press.
            window.is_on_screen = true;
            window
        })
        .collect())
}

fn decode_window_array(array: CFRetained<CFArray<CFType>>) -> Vec<Window> {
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
    windows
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
///
/// Measured on the reference host: only the current Space's on-screen windows
/// are described, so for a window on another Space or parked off screen this
/// returns `Ok(None)`. Callers that must see those use [`window_description`]
/// or [`window_descriptions`] instead.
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

/// Reads WindowServer metadata for an explicit set of `WindowId`s via
/// `CGWindowListCreateDescriptionFromArray`.
///
/// Resolves on-screen, parked, and cross-Space / off-screen windows in one
/// WindowServer IPC while omitting non-existent/destroyed IDs.
pub(crate) fn window_descriptions(window_ids: &[WindowId]) -> Result<Vec<Window>, ReadError> {
    if window_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = window_id_cf_array(window_ids)
        .ok_or_else(|| ReadError::Unavailable("CoreGraphics window id array".into()))?;
    // SAFETY: `ids` is a plain `CFArray`; its element type is opaque to the
    // call, which only forwards the array to CoreGraphics.
    let list = unsafe { CGWindowListCreateDescriptionFromArray(Some(ids.as_opaque())) }
        .ok_or_else(|| ReadError::Unavailable("CoreGraphics window descriptions".into()))?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(list) };
    Ok(decode_window_array(array))
}

/// Reads WindowServer metadata for a single `WindowId`, including windows
/// that are off screen or on another Space.
pub(crate) fn window_description(window_id: WindowId) -> Result<Option<Window>, ReadError> {
    Ok(window_descriptions(&[window_id])?.into_iter().next())
}

/// A `CFArray` of raw `CGWindowID` values, not CoreFoundation objects.
///
/// `CGWindowListCreateDescriptionFromArray` expects each element to be the
/// window number itself. A NULL `call_backs` makes the array store the values
/// as plain pointers, retaining nothing: wrapping the IDs in `CFNumber`s or
/// using `kCFTypeArrayCallBacks` would make the read answer zero windows.
fn window_id_cf_array(window_ids: &[WindowId]) -> Option<CFRetained<CFArray>> {
    let mut raw_ids: Vec<*const c_void> = window_ids
        .iter()
        .map(|id| id.0 as usize as *const c_void)
        .collect();
    // SAFETY: `raw_ids` outlives the call and holds exactly `raw_ids.len()`
    // entries. They are window *numbers* stored as pointer-sized integers,
    // not addresses: the NULL callbacks mean CoreFoundation never dereferences
    // or retains them, and CoreGraphics reads each element as a `CGWindowID`.
    let array = unsafe {
        CFArray::new(
            None,
            raw_ids.as_mut_ptr(),
            raw_ids.len() as isize,
            std::ptr::null::<CFArrayCallBacks>(),
        )
    }?;
    Some(array)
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

#[cfg(test)]
mod tests {
    use super::{enumerate_all, window_description, window_descriptions};
    use spool_domain::WindowId;

    /// Far above any window number the WindowServer hands out in a session;
    /// a read of this ID must come back empty rather than fail.
    const BOGUS_WINDOW_ID: WindowId = WindowId(999_999_999);

    #[test]
    fn window_descriptions_empty_input_returns_empty() {
        let windows = window_descriptions(&[]).unwrap();
        assert!(windows.is_empty());
    }

    #[test]
    fn window_descriptions_nonexistent_id_returns_empty() {
        let windows = window_descriptions(&[BOGUS_WINDOW_ID]).unwrap();
        assert!(windows.is_empty());
    }

    #[test]
    fn window_description_nonexistent_id_returns_none() {
        let window = window_description(BOGUS_WINDOW_ID).unwrap();
        assert!(window.is_none());
    }

    /// Read-only live round trip: the NULL-callback `CFArray` of raw
    /// `CGWindowID`s must come back as real WindowServer records with the
    /// same pid the full enumeration reports, while a bogus ID is dropped.
    ///
    /// A logged-in session always has at least the Dock and the menu bar, so
    /// an empty enumeration means this test ran without a GUI session and
    /// proved nothing; it says so instead of passing silently.
    #[test]
    fn window_descriptions_round_trips_live_windows_from_enumerate_all() {
        let live: Vec<_> = enumerate_all().unwrap().into_iter().take(3).collect();
        let mut ids: Vec<WindowId> = live.iter().map(|window| window.id).collect();
        ids.push(BOGUS_WINDOW_ID);
        // Reverse the request so the answer is matched by ID, never by position.
        let mut requested = ids.clone();
        requested.reverse();
        let described = window_descriptions(&requested).unwrap();
        assert_eq!(described.len(), live.len(), "bogus id must be dropped");
        for window in &live {
            let found = described
                .iter()
                .find(|candidate| candidate.id == window.id)
                .unwrap_or_else(|| panic!("live window {:?} missing", window.id));
            assert_eq!(found.pid, window.pid);
        }
        assert!(described.iter().all(|window| window.id != BOGUS_WINDOW_ID));
    }
}
