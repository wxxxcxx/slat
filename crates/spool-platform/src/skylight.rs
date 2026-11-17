use libloading::Library;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGSize,
};
use spool_domain::{
    DisplayId, ReadError, SpaceId, SpaceSwitchOutcome, SpaceType, WindowId, WindowLimits,
    WindowSpaceMoveOutcome,
};
use std::ptr::NonNull;
use std::sync::OnceLock;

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
    perform_bridged_window_operation: Option<unsafe extern "C" fn(*mut AnyObject)>,
    move_windows_to_managed_space: Option<unsafe extern "C" fn(i32, *const CFArray, u64)>,
    copy_managed_display_spaces: unsafe extern "C" fn(i32) -> *mut CFArray,
    managed_display_set_current_space: Option<unsafe extern "C" fn(i32, *const CFString, u64)>,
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
        perform_bridged_window_operation: unsafe {
            library
                .get::<unsafe extern "C" fn(*mut AnyObject)>(
                    b"__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation\0",
                )
                .ok()
                .map(|symbol| *symbol)
        },
        move_windows_to_managed_space: unsafe {
            library
                .get::<unsafe extern "C" fn(i32, *const CFArray, u64)>(
                    b"SLSMoveWindowsToManagedSpace\0",
                )
                .ok()
                .map(|symbol| *symbol)
        },
        copy_managed_display_spaces: symbol!(
            "SLSCopyManagedDisplaySpaces",
            unsafe extern "C" fn(i32) -> *mut CFArray
        ),
        managed_display_set_current_space: unsafe {
            library
                .get::<unsafe extern "C" fn(i32, *const CFString, u64)>(
                    b"SLSManagedDisplaySetCurrentSpace\0",
                )
                .ok()
                .map(|symbol| *symbol)
        },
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

pub(crate) fn move_windows_to_space(
    window_ids: &[WindowId],
    space: SpaceId,
) -> WindowSpaceMoveOutcome {
    if window_ids.is_empty() {
        return WindowSpaceMoveOutcome::Failed;
    }
    let Ok(api) = api() else {
        return WindowSpaceMoveOutcome::Unsupported;
    };
    let numbers = window_ids
        .iter()
        .map(|window_id| CFNumber::new_i32(window_id.0 as i32))
        .collect::<Vec<_>>();
    let windows = CFArray::from_retained_objects(&numbers);

    if let Some(perform) = api.perform_bridged_window_operation
        && let Some(class) = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation")
    {
        let allocated: *mut AnyObject = unsafe { msg_send![class, alloc] };
        if allocated.is_null() {
            return WindowSpaceMoveOutcome::Failed;
        }
        let operation: *mut AnyObject = unsafe {
            msg_send![
                allocated,
                initWithWindows: windows.as_opaque(),
                spaceID: space.0
            ]
        };
        let Some(operation) = (unsafe { Retained::from_raw(operation) }) else {
            let _ = unsafe { Retained::from_raw(allocated) };
            return WindowSpaceMoveOutcome::Failed;
        };
        unsafe { perform(&*operation as *const AnyObject as *mut AnyObject) };
        return WindowSpaceMoveOutcome::Dispatched;
    }

    let Some(move_windows) = api.move_windows_to_managed_space else {
        return WindowSpaceMoveOutcome::Unsupported;
    };
    let connection = unsafe { (api.main_connection_id)() };
    unsafe { move_windows(connection, windows.as_opaque(), space.0) };
    WindowSpaceMoveOutcome::Dispatched
}

pub(crate) fn switch_space(space: SpaceId, display: &DisplayId) -> SpaceSwitchOutcome {
    let Ok(api) = api() else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let Some(setter) = api.managed_display_set_current_space else {
        return SpaceSwitchOutcome::Unsupported;
    };
    let connection = unsafe { (api.main_connection_id)() };
    let display_uuid = CFString::from_str(&display.0);
    unsafe { setter(connection, &*display_uuid, space.0) };

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if managed_display_spaces().is_ok_and(|displays| {
            displays
                .iter()
                .find(|candidate| &candidate.display_id == display)
                .is_some_and(|candidate| candidate.current_space == Some(space))
        }) {
            return SpaceSwitchOutcome::Switched;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    SpaceSwitchOutcome::Failed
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
