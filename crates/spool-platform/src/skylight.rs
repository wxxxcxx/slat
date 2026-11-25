use libloading::Library;
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGSize,
};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventTapLocation};
use spool_domain::{
    DisplayId, ReadError, SpaceId, SpaceSwitchOutcome, SpaceType, WindowId, WindowLimits,
};
use std::collections::BTreeSet;
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ManagedDisplaySpaces {
    pub display_id: DisplayId,
    pub spaces: Vec<(SpaceId, SpaceType)>,
    pub current_space: Option<SpaceId>,
}

#[derive(Clone, Copy)]
struct SkyLightApi {
    main_connection_id: unsafe extern "C" fn() -> i32,
    get_active_space: unsafe extern "C" fn(i32) -> u64,
    copy_managed_display_spaces: unsafe extern "C" fn(i32) -> *mut CFArray,
    copy_spaces_for_windows: unsafe extern "C" fn(i32, i32, *const CFArray) -> *mut CFArray,
    window_query_windows: unsafe extern "C" fn(i32, *const CFArray, isize) -> *mut CFType,
    window_query_result_copy_windows: unsafe extern "C" fn(*const CFType) -> *mut CFType,
    window_iterator_advance: unsafe extern "C" fn(*const CFType) -> bool,
    window_iterator_get_window_id: unsafe extern "C" fn(*const CFType) -> u32,
    window_iterator_get_constraints:
        unsafe extern "C" fn(*const CFType, *mut CGSize, *mut CGSize, *mut CGSize),
}

pub(crate) fn active_space() -> Result<SpaceId, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    Ok(SpaceId(unsafe { (api.get_active_space)(connection) }))
}

pub(crate) fn managed_display_spaces() -> Result<Vec<ManagedDisplaySpaces>, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let pointer = unsafe { (api.copy_managed_display_spaces)(connection) };
    let array = created_array(pointer, "SLSCopyManagedDisplaySpaces")?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(array) };
    let mut displays = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        let Some(entry) = array.get(index) else {
            continue;
        };
        let Ok(dictionary) = entry.downcast::<CFDictionary>() else {
            continue;
        };
        let dictionary =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(dictionary) };
        let Some(display_id) = string_value(&dictionary, "Display Identifier") else {
            continue;
        };
        let mut spaces = Vec::new();
        if let Some(value) = dictionary.get(&CFString::from_static_str("Spaces"))
            && let Ok(raw_spaces) = value.downcast::<CFArray>()
        {
            let raw_spaces = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(raw_spaces) };
            for space_index in 0..raw_spaces.len() {
                let Some(raw_space) = raw_spaces.get(space_index) else {
                    continue;
                };
                let Ok(space_dictionary) = raw_space.downcast::<CFDictionary>() else {
                    continue;
                };
                let space_dictionary = unsafe {
                    CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(space_dictionary)
                };
                if let Some(space_id) = space_id(&space_dictionary) {
                    let space_type = number_value(&space_dictionary, "type")
                        .map(|value| SpaceType::from_raw(value as i32))
                        .unwrap_or(SpaceType::Other(-1));
                    spaces.push((space_id, space_type));
                }
            }
        }
        let current_space = dictionary
            .get(&CFString::from_static_str("Current Space"))
            .and_then(|value| value.downcast::<CFDictionary>().ok())
            .map(|value| unsafe {
                CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(value)
            })
            .and_then(|dictionary| space_id(&dictionary));
        displays.push(ManagedDisplaySpaces {
            display_id: DisplayId(display_id),
            spaces,
            current_space,
        });
    }
    Ok(displays)
}

pub(crate) fn spaces_for_window(window_id: WindowId) -> Result<Vec<SpaceId>, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let window_number = CFNumber::new_i32(window_id.0 as i32);
    let windows = CFArray::from_retained_objects(&[window_number]);
    let pointer = unsafe { (api.copy_spaces_for_windows)(connection, 0x7, windows.as_opaque()) };
    let array = created_array(pointer, "SLSCopySpacesForWindows")?;
    let array = unsafe { CFRetained::cast_unchecked::<CFArray<CFNumber>>(array) };
    let mut spaces = Vec::with_capacity(array.len());
    for index in 0..array.len() {
        if let Some(number) = array.get(index)
            && let Some(value) = number.as_i64()
        {
            spaces.push(SpaceId(value as u64));
        }
    }
    Ok(spaces)
}

pub(crate) fn constraints(window_id: WindowId) -> Result<WindowLimits, ReadError> {
    let api = api()?;
    let connection = unsafe { (api.main_connection_id)() };
    let window_number = CFNumber::new_i32(window_id.0 as i32);
    let windows = CFArray::from_retained_objects(&[window_number]);
    let query_pointer = unsafe { (api.window_query_windows)(connection, windows.as_opaque(), 1) };
    let query = created_type(query_pointer, "SLSWindowQueryWindows")?;
    let iterator_pointer = unsafe { (api.window_query_result_copy_windows)(&*query) };
    let iterator = created_type(iterator_pointer, "SLSWindowQueryResultCopyWindows")?;
    while unsafe { (api.window_iterator_advance)(&*iterator) } {
        if unsafe { (api.window_iterator_get_window_id)(&*iterator) } != window_id.0 {
            continue;
        }
        let mut minimum = CGSize::new(0.0, 0.0);
        let mut maximum = CGSize::new(0.0, 0.0);
        let mut current = CGSize::new(0.0, 0.0);
        unsafe {
            (api.window_iterator_get_constraints)(
                &*iterator,
                &mut minimum,
                &mut maximum,
                &mut current,
            )
        }
        let (min_width, min_width_known) = constraint_minimum(minimum.width);
        let (min_height, min_height_known) = constraint_minimum(minimum.height);
        let (max_width, max_width_known) = constraint_maximum(maximum.width);
        let (max_height, max_height_known) = constraint_maximum(maximum.height);
        return Ok(WindowLimits {
            min_width,
            min_height,
            max_width,
            max_height,
            min_width_known,
            min_height_known,
            max_width_known,
            max_height_known,
        });
    }
    Err(ReadError::Platform(format!(
        "WindowServer returned no constraints for window #{}",
        window_id.0
    )))
}

fn api() -> Result<&'static SkyLightApi, ReadError> {
    static API: OnceLock<Result<SkyLightApi, String>> = OnceLock::new();
    API.get_or_init(load_api)
        .as_ref()
        .map_err(|error| ReadError::Unavailable(format!("SkyLight read capabilities ({error})")))
}

fn load_api() -> Result<SkyLightApi, String> {
    let library = Box::leak(Box::new(unsafe {
        Library::new(SKYLIGHT_PATH).map_err(|error| format!("dlopen SkyLight: {error}"))?
    }));
    macro_rules! symbol {
        ($name:literal, $type:ty) => {{
            let symbol = unsafe {
                library
                    .get::<$type>(concat!($name, "\0").as_bytes())
                    .map_err(|error| format!("missing {}: {error}", $name))?
            };
            *symbol
        }};
    }
    Ok(SkyLightApi {
        main_connection_id: symbol!("SLSMainConnectionID", unsafe extern "C" fn() -> i32),
        get_active_space: symbol!("SLSGetActiveSpace", unsafe extern "C" fn(i32) -> u64),
        copy_managed_display_spaces: symbol!(
            "SLSCopyManagedDisplaySpaces",
            unsafe extern "C" fn(i32) -> *mut CFArray
        ),
        copy_spaces_for_windows: symbol!(
            "SLSCopySpacesForWindows",
            unsafe extern "C" fn(i32, i32, *const CFArray) -> *mut CFArray
        ),
        window_query_windows: symbol!(
            "SLSWindowQueryWindows",
            unsafe extern "C" fn(i32, *const CFArray, isize) -> *mut CFType
        ),
        window_query_result_copy_windows: symbol!(
            "SLSWindowQueryResultCopyWindows",
            unsafe extern "C" fn(*const CFType) -> *mut CFType
        ),
        window_iterator_advance: symbol!(
            "SLSWindowIteratorAdvance",
            unsafe extern "C" fn(*const CFType) -> bool
        ),
        window_iterator_get_window_id: symbol!(
            "SLSWindowIteratorGetWindowID",
            unsafe extern "C" fn(*const CFType) -> u32
        ),
        window_iterator_get_constraints: symbol!(
            "SLSWindowIteratorGetConstraints",
            unsafe extern "C" fn(*const CFType, *mut CGSize, *mut CGSize, *mut CGSize)
        ),
    })
}

/// How long the readback waits for the WindowServer composite to settle after
/// the gesture. A non-animated switch lands in a few frames; the budget only
/// absorbs a slow display and the composite readback that follows.
const SWITCH_DEADLINE: Duration = Duration::from_secs(2);
const SWITCH_POLL: Duration = Duration::from_millis(50);

/// Private CGEvent fields used by the SIP-on gesture fallback yabai ships.
/// They are not public API and may move between macOS releases; the switch
/// reports a failure instead of guessing when the readback never settles.
const GESTURE_EVENT_TYPE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(55);
const GESTURE_HID_TYPE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(110);
const SWIPE_MOTION: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(123);
const SWIPE_PROGRESS: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(124);
const SWIPE_VELOCITY_X: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(129);
const GESTURE_PHASE: objc2_core_graphics::CGEventField = objc2_core_graphics::CGEventField(132);
const LEFT_ARROW_KEYCODE: u16 = 0x7b;
const RIGHT_ARROW_KEYCODE: u16 = 0x7c;

/// The WindowServer's menu-bar window for one Space. Two of these on screen at
/// once, belonging to different Spaces, is the composite state this switch
/// must never leave behind.
const WINDOW_SERVER_OWNER: &str = "Window Server";
const MENU_BAR_LAYER: i32 = 24;

/// Switch the display's current Space by asking the system to perform its own
/// transition.
///
/// The private `SLSManagedDisplaySetCurrentSpace` write is deliberately not
/// used: it updates the current-Space pointer without the shown-Space
/// bookkeeping, and the WindowServer keeps compositing the departed Space next
/// to the new one. A failure is reported as a failure; there is no quiet
/// fallback that could leave that state behind (ADR-0033, pending).
pub(crate) fn switch_space(space: SpaceId, display: &DisplayId) -> SpaceSwitchOutcome {
    switch_space_with_transport(space, display, false)
}

/// `animate` selects the archived animated transport (`Ctrl+Fn+←/→`). No config
/// option is wired to it yet; the product always uses the non-animated swipe.
fn switch_space_with_transport(
    space: SpaceId,
    display: &DisplayId,
    animate: bool,
) -> SpaceSwitchOutcome {
    let inventory = match managed_display_spaces() {
        Ok(inventory) => inventory,
        Err(_) => return SpaceSwitchOutcome::Unsupported,
    };
    let Some(entry) = inventory
        .iter()
        .find(|candidate| &candidate.display_id == display)
    else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let Some(current) = entry.current_space else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let order = entry
        .spaces
        .iter()
        .map(|(space, _)| *space)
        .collect::<Vec<_>>();
    let Some(delta) = native_space_gesture_delta(&order, current, space) else {
        return SpaceSwitchOutcome::Unsupported;
    };

    if delta == 0 {
        return if readback_settled(&inventory, display, space) {
            SpaceSwitchOutcome::Noop
        } else {
            // The display already reports the target, but its composite still
            // carries a second Space's menu bar. There is no gesture to make;
            // report the residual state instead of claiming a clean switch.
            SpaceSwitchOutcome::Failed
        };
    }

    // Synthetic input only reaches other processes while this one holds
    // Accessibility. Posting without it would time out as a failed switch with
    // no clue why, so the transport is reported as unavailable instead.
    if !crate::accessibility::accessibility_granted() {
        return SpaceSwitchOutcome::Unsupported;
    }
    let posted = if animate {
        post_animated_space_shortcut(delta)
    } else {
        post_native_space_gesture(delta)
    };
    if !posted {
        return SpaceSwitchOutcome::Unsupported;
    }

    let deadline = Instant::now() + SWITCH_DEADLINE;
    while Instant::now() < deadline {
        if let Ok(inventory) = managed_display_spaces()
            && readback_settled(&inventory, display, space)
        {
            return SpaceSwitchOutcome::Switched;
        }
        std::thread::sleep(SWITCH_POLL);
    }
    SpaceSwitchOutcome::Failed
}

/// The signed number of gesture steps between two Spaces inside one display's
/// own Space order.
///
/// The order is the display's, not a global sort: two displays interleave their
/// Space IDs, and stepping by the numeric difference would land on the wrong
/// screen. `None` means the gesture cannot be derived (an unreadable current
/// Space, or a Space that does not live on this display).
fn native_space_gesture_delta(
    spaces: &[SpaceId],
    current: SpaceId,
    target: SpaceId,
) -> Option<isize> {
    let current = spaces.iter().position(|space| *space == current)?;
    let target = spaces.iter().position(|space| *space == target)?;
    Some(target as isize - current as isize)
}

fn post_native_space_gesture(delta: isize) -> bool {
    if delta == 0 {
        return true;
    }
    // A null source keeps the user's held modifiers out of the synthetic
    // event: the switch may be requested from an `alt+<n>` hotkey, and the
    // gesture must not carry that Option flag into the WindowServer.
    let Some(event) = CGEvent::new(None) else {
        return false;
    };
    CGEvent::set_flags(Some(&event), CGEventFlags::empty());
    let sign = if delta > 0 { 1.0 } else { -1.0 };
    CGEvent::set_integer_value_field(Some(&event), GESTURE_EVENT_TYPE, 30);
    CGEvent::set_integer_value_field(Some(&event), GESTURE_HID_TYPE, 23);
    CGEvent::set_integer_value_field(Some(&event), SWIPE_MOTION, 1);
    CGEvent::set_double_value_field(Some(&event), SWIPE_PROGRESS, sign);
    CGEvent::set_double_value_field(Some(&event), SWIPE_VELOCITY_X, sign * 9999.0);
    for _ in 0..delta.unsigned_abs() {
        CGEvent::set_integer_value_field(Some(&event), GESTURE_PHASE, 1);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
        CGEvent::set_integer_value_field(Some(&event), GESTURE_PHASE, 4);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    true
}

/// The animated transport's key chord for one step.
fn space_shortcut(delta: isize) -> Option<(u16, CGEventFlags)> {
    if delta == 0 {
        return None;
    }
    let keycode = if delta > 0 {
        RIGHT_ARROW_KEYCODE
    } else {
        LEFT_ARROW_KEYCODE
    };
    Some((
        keycode,
        CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
    ))
}

fn post_animated_space_shortcut(delta: isize) -> bool {
    let Some((keycode, flags)) = space_shortcut(delta) else {
        return true;
    };
    for _ in 0..delta.unsigned_abs() {
        for key_down in [true, false] {
            let Some(event) = CGEvent::new_keyboard_event(None, keycode, key_down) else {
                return false;
            };
            // Replace, never merge: a held `alt` from the space hotkey must
            // not ride along into the synthetic chord.
            CGEvent::set_flags(Some(&event), flags);
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompositeVerdict {
    /// Every on-screen menu bar belongs to a Space that is currently shown.
    Settled,
    /// A menu bar of a Space that is not currently shown is still on screen:
    /// the WindowServer is compositing both Spaces.
    Stale,
    /// The composite could not be read, so it cannot be called settled.
    Unreadable,
}

fn readback_settled(
    inventory: &[ManagedDisplaySpaces],
    display: &DisplayId,
    target: SpaceId,
) -> bool {
    let Some(entry) = inventory
        .iter()
        .find(|candidate| &candidate.display_id == display)
    else {
        return false;
    };
    entry.current_space == Some(target) && composite_verdict(inventory) == CompositeVerdict::Settled
}

/// Whether the WindowServer is still compositing a Space that is not currently
/// shown on any display.
///
/// The per-Space menu bar is the WindowServer's own window (`layer` 24), so its
/// presence is a fact about the composite rather than about any application.
/// A menu bar whose Space list misses every currently shown Space means the
/// departed Space is still being drawn.
fn composite_verdict(inventory: &[ManagedDisplaySpaces]) -> CompositeVerdict {
    let visible = inventory
        .iter()
        .filter_map(|display| display.current_space)
        .collect::<BTreeSet<_>>();
    if visible.is_empty() {
        return CompositeVerdict::Unreadable;
    }
    let Ok(windows) = crate::cg::enumerate_on_screen() else {
        return CompositeVerdict::Unreadable;
    };
    for window in windows {
        let is_menu_bar = window.app_name.as_deref() == Some(WINDOW_SERVER_OWNER)
            && window
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.raw_layer == MENU_BAR_LAYER);
        if !is_menu_bar {
            continue;
        }
        let Ok(spaces) = spaces_for_window(window.id) else {
            // A menu bar whose membership cannot be read is not evidence that
            // the composite is clean (ADR-0032: unreadable is not healthy).
            return CompositeVerdict::Unreadable;
        };
        if menu_bar_is_stale(&spaces, &visible) {
            return CompositeVerdict::Stale;
        }
    }
    CompositeVerdict::Settled
}

fn menu_bar_is_stale(menu_bar_spaces: &[SpaceId], visible: &BTreeSet<SpaceId>) -> bool {
    !menu_bar_spaces.is_empty() && menu_bar_spaces.iter().all(|space| !visible.contains(space))
}

fn created_array(pointer: *mut CFArray, operation: &str) -> Result<CFRetained<CFArray>, ReadError> {
    NonNull::new(pointer)
        .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
        .ok_or_else(|| ReadError::Unavailable(operation.into()))
}

fn created_type(pointer: *mut CFType, operation: &str) -> Result<CFRetained<CFType>, ReadError> {
    NonNull::new(pointer)
        .map(|pointer| unsafe { CFRetained::from_raw(pointer) })
        .ok_or_else(|| ReadError::Unavailable(operation.into()))
}

fn string_value(dictionary: &CFDictionary<CFString, CFType>, key: &str) -> Option<String> {
    dictionary
        .get(&CFString::from_str(key))
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|value| value.to_string())
}

fn number_value(dictionary: &CFDictionary<CFString, CFType>, key: &str) -> Option<i64> {
    dictionary
        .get(&CFString::from_str(key))
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|value| value.as_i64())
}

fn space_id(dictionary: &CFDictionary<CFString, CFType>) -> Option<SpaceId> {
    number_value(dictionary, "id64")
        .or_else(|| number_value(dictionary, "ManagedSpaceID"))
        .map(|value| SpaceId(value as u64))
}

fn constraint_minimum(value: f64) -> (Option<f64>, bool) {
    if !value.is_finite() || value <= 0.0 {
        (None, false)
    } else {
        (Some(value), true)
    }
}

fn constraint_maximum(value: f64) -> (Option<f64>, bool) {
    if !value.is_finite() || value >= 50_000.0 {
        (None, true)
    } else if value > 0.0 {
        (Some(value), true)
    } else {
        (None, false)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LEFT_ARROW_KEYCODE, RIGHT_ARROW_KEYCODE, menu_bar_is_stale, native_space_gesture_delta,
        readback_settled, space_shortcut,
    };
    use objc2_core_graphics::CGEventFlags;
    use spool_domain::{DisplayId, SpaceId, SpaceType};
    use std::collections::BTreeSet;

    #[test]
    fn gesture_delta_follows_the_displays_own_space_order() {
        let spaces = [SpaceId(10), SpaceId(20), SpaceId(30), SpaceId(40)];
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(10), SpaceId(40)),
            Some(3)
        );
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(40), SpaceId(20)),
            Some(-2)
        );
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(20), SpaceId(20)),
            Some(0)
        );
    }

    /// Two displays interleave their Space IDs. The step count must come from
    /// this display's own order, never from the numeric difference between IDs.
    #[test]
    fn gesture_delta_ignores_spaces_that_live_on_another_display() {
        let display_a = [SpaceId(1), SpaceId(3), SpaceId(5)];
        let display_b = [SpaceId(2), SpaceId(4), SpaceId(6)];
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(5)),
            Some(2)
        );
        assert_eq!(
            native_space_gesture_delta(&display_b, SpaceId(4), SpaceId(2)),
            Some(-1)
        );
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(1), SpaceId(6)),
            None,
            "a target that is not on this display has no gesture delta"
        );
        assert_eq!(
            native_space_gesture_delta(&display_a, SpaceId(4), SpaceId(1)),
            None,
            "an unreadable current Space has no gesture delta"
        );
    }

    #[test]
    fn gesture_delta_is_zero_for_the_current_space() {
        let spaces = [SpaceId(7), SpaceId(8)];
        assert_eq!(
            native_space_gesture_delta(&spaces, SpaceId(8), SpaceId(8)),
            Some(0)
        );
    }

    #[test]
    fn animated_transport_uses_control_fn_arrows() {
        let (forward, flags) = space_shortcut(2).unwrap();
        assert_eq!(forward, RIGHT_ARROW_KEYCODE);
        assert!(flags.contains(CGEventFlags::MaskControl));
        assert!(flags.contains(CGEventFlags::MaskSecondaryFn));
        let (back, _) = space_shortcut(-1).unwrap();
        assert_eq!(back, LEFT_ARROW_KEYCODE);
        assert_eq!(space_shortcut(0), None);
    }

    #[test]
    fn a_menu_bar_of_a_space_that_is_not_shown_is_stale() {
        let visible = BTreeSet::from([SpaceId(1)]);
        assert!(menu_bar_is_stale(&[SpaceId(3987)], &visible));
        assert!(!menu_bar_is_stale(&[SpaceId(1)], &visible));
        assert!(!menu_bar_is_stale(&[SpaceId(1), SpaceId(3987)], &visible));
        assert!(!menu_bar_is_stale(&[], &visible));
    }

    #[test]
    fn readback_requires_the_target_space_before_reading_the_composite() {
        let display = DisplayId("A".into());
        let inventory = [display_entry("A", 1, &[1, 2])];
        assert!(!readback_settled(&inventory, &display, SpaceId(2)));
        assert!(!readback_settled(
            &inventory,
            &DisplayId("B".into()),
            SpaceId(1)
        ));
    }

    fn display_entry(id: &str, current: u64, spaces: &[u64]) -> super::ManagedDisplaySpaces {
        super::ManagedDisplaySpaces {
            display_id: DisplayId(id.into()),
            spaces: spaces
                .iter()
                .map(|space| (SpaceId(*space), SpaceType::UserDesktop))
                .collect(),
            current_space: Some(SpaceId(current)),
        }
    }
}
