use objc2_core_foundation::{
    CFArray, CFArrayCallBacks, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGDisplayCopyDisplayMode, CGDisplayMode, CGGetActiveDisplayList, CGMainDisplayID,
    CGPreflightScreenCaptureAccess, CGWindowListCopyWindowInfo,
    CGWindowListCreateDescriptionFromArray, CGWindowListOption, kCGWindowAlpha, kCGWindowBounds,
    kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
    kCGWindowSharingState,
};
use slat_platform_api::legacy::{
    DisplayId, ProcessId, ReadError, Rect, Window, WindowId, WindowLayer, WindowSnapshot,
    sane_refresh_rate_hz,
};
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

/// The active displays whose mode the WindowServer reports.
///
/// `CGGetActiveDisplayList` answers the displays currently driving a mode,
/// which is exactly the set a refresh rate read can name.
fn active_display_ids() -> Vec<u32> {
    let mut count = 0u32;
    // SAFETY: a null display buffer is the documented count-only query; the
    // call writes nothing but `count`.
    let status = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    if status.0 != 0 || count == 0 {
        return Vec::new();
    }
    let mut displays = vec![0u32; count as usize];
    // SAFETY: `displays` has exactly `count` slots and the call fills at most
    // that many; `count` is rewritten with the number actually filled.
    let status = unsafe { CGGetActiveDisplayList(count, displays.as_mut_ptr(), &mut count) };
    if status.0 != 0 {
        return Vec::new();
    }
    displays.truncate((count as usize).min(displays.len()));
    displays
}

/// The CoreGraphics display an engine [`DisplayId`] names.
///
/// Engine display ids are the UUID strings [`crate::appkit::displays`]
/// publishes, so the lookup compares each active display's own UUID. `"Main"`
/// is the synthetic id the Space reads fall back to and maps to
/// `CGMainDisplayID`.
fn cg_display_id(display: &DisplayId) -> Option<u32> {
    if display.0 == "Main" {
        return Some(CGMainDisplayID());
    }
    active_display_ids().into_iter().find(|candidate| {
        crate::appkit::display_id(*candidate).is_some_and(|uuid| uuid == *display)
    })
}

/// The raw refresh rate CoreGraphics reports for one display's current mode.
fn raw_refresh_rate_hz(display: u32) -> Option<f64> {
    let mode = CGDisplayCopyDisplayMode(display)?;
    Some(CGDisplayMode::refresh_rate(Some(&mode)))
}

/// A mode's reported rate as the value the port may answer.
///
/// A mode reports `0` when the host cannot answer for that display, and a
/// value above [`slat_platform_api::legacy::REFRESH_RATE_SANITY_MAX_HZ`] is an
/// uninitialized mode rather than a measurement. Both are read failures, not
/// measurements, so [`sane_refresh_rate_hz`] maps them to `None` and a caller
/// only ever sees a number it may act on.
fn usable_refresh_rate(raw: f64) -> Option<f64> {
    sane_refresh_rate_hz(raw)
}

/// One display's current refresh rate in Hz, `None` when it cannot be read.
///
/// This reads the display's *current* mode, never a cached one: a mode change
/// must be visible on the next animation, not after the next reconcile.
pub(crate) fn display_refresh_rate_hz(display: &DisplayId) -> Option<f64> {
    let cg_id = cg_display_id(display)?;
    raw_refresh_rate_hz(cg_id).and_then(usable_refresh_rate)
}

#[cfg(test)]
mod tests {
    use super::{
        CGMainDisplayID, cg_display_id, display_refresh_rate_hz, enumerate_all,
        raw_refresh_rate_hz, window_description, window_descriptions,
    };
    use slat_platform_api::legacy::{DisplayId, WindowId};

    /// Far above any window number the WindowServer hands out in a session;
    /// a read of this ID must come back empty rather than fail.
    const BOGUS_WINDOW_ID: WindowId = WindowId(999_999_999);

    #[test]
    fn mode_reported_rates_are_filtered_to_none() {
        for raw in [0.0, -60.0, 300.0, f64::NAN, f64::INFINITY] {
            assert_eq!(super::usable_refresh_rate(raw), None, "raw {raw}");
        }
        assert_eq!(super::usable_refresh_rate(60.0), Some(60.0));
        assert_eq!(super::usable_refresh_rate(120.0), Some(120.0));
    }

    #[test]
    fn unknown_display_has_no_refresh_rate() {
        let display = DisplayId("no-such-display".into());
        assert_eq!(cg_display_id(&display), None);
        assert_eq!(display_refresh_rate_hz(&display), None);
    }

    #[test]
    fn main_alias_resolves_to_the_main_display() {
        assert_eq!(
            cg_display_id(&DisplayId("Main".into())),
            Some(CGMainDisplayID())
        );
    }

    /// Live read: the main display's mode answers either a usable rate or
    /// nothing at all. When a mode exists but reports an impossible value,
    /// that value must have been filtered, not returned.
    ///
    /// A session with WindowServer windows always names its main display, so
    /// the read cannot be skipped green there: only a session with no windows
    /// (no GUI to animate on) may report that it had nothing to read.
    #[test]
    fn main_display_rate_is_sane_or_unreadable() {
        let cg_id = CGMainDisplayID();
        let windows = enumerate_all().unwrap_or_default().len();
        let Some(uuid) = crate::appkit::display_id(cg_id) else {
            assert_eq!(
                windows, 0,
                "a session with {windows} WindowServer windows must name its main display"
            );
            return;
        };
        assert_eq!(cg_display_id(&uuid), Some(cg_id));
        let raw = raw_refresh_rate_hz(cg_id);
        match display_refresh_rate_hz(&uuid) {
            Some(hz) => assert!(
                hz > 0.0 && hz <= slat_platform_api::legacy::REFRESH_RATE_SANITY_MAX_HZ,
                "rate {hz} escaped the sanity filter"
            ),
            None => assert!(
                raw.is_none_or(|raw| super::usable_refresh_rate(raw).is_none()),
                "a usable raw rate {raw:?} was filtered away"
            ),
        }
    }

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
