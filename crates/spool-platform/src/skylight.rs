use libloading::Library;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGSize,
};
use objc2_foundation::{NSArray, NSNumber};
use spool_domain::{
    DisplayId, ReadError, SpaceId, SpaceSwitchOutcome, SpaceType, WindowId, WindowLimits,
    WindowSpaceMoveOutcome,
};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::NonNull;
use std::sync::OnceLock;

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
const BRIDGED_MOVE_DISPATCHER: &str = "__ZL54SLSPerformAsynchronousBridgedWindowManagementOperationP47SLSAsynchronousBridgedWindowManagementOperation";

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
    dispatch_window_space_move(
        || try_move_windows_via_macho(window_ids, space),
        || {
            let Some(move_windows) = api.move_windows_to_managed_space else {
                return false;
            };
            let numbers = window_ids
                .iter()
                .map(|window_id| CFNumber::new_i32(window_id.0 as i32))
                .collect::<Vec<_>>();
            let windows = CFArray::from_retained_objects(&numbers);
            let connection = unsafe { (api.main_connection_id)() };
            unsafe { move_windows(connection, windows.as_opaque(), space.0) };
            true
        },
    )
}

fn dispatch_window_space_move(
    bridged_move: impl FnOnce() -> Result<(), String>,
    legacy_move: impl FnOnce() -> bool,
) -> WindowSpaceMoveOutcome {
    if bridged_move().is_ok() || legacy_move() {
        WindowSpaceMoveOutcome::Dispatched
    } else {
        WindowSpaceMoveOutcome::Unsupported
    }
}

fn try_move_windows_via_macho(window_ids: &[WindowId], space: SpaceId) -> Result<(), String> {
    if window_ids.is_empty() {
        return Err("empty window list".into());
    }
    let dispatcher = macho_symbol(
        "/System/Library/PrivateFrameworks/SkyLight.framework",
        BRIDGED_MOVE_DISPATCHER,
    )
    .ok_or_else(|| "Mach-O dispatcher unavailable".to_string())?;
    let class = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation")
        .ok_or_else(|| "move operation class unavailable".to_string())?;
    let initializer = class
        .instance_method(objc2::sel!(initWithWindows:spaceID:))
        .ok_or_else(|| "move operation initializer unavailable".to_string())?;
    let encoding =
        unsafe { objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method) };
    if encoding.is_null() || unsafe { CStr::from_ptr(encoding) }.to_bytes() != b"@32@0:8@16Q24" {
        return Err("move operation initializer ABI changed".into());
    }

    let numbers = window_ids
        .iter()
        .map(|window_id| NSNumber::new_u32(window_id.0))
        .collect::<Vec<_>>();
    let windows = NSArray::from_retained_slice(&numbers);
    let allocated = unsafe { objc2::ffi::class_createInstance(class, 0) };
    if allocated.is_null() {
        return Err("move operation allocation failed".into());
    }
    let operation: *mut AnyObject = unsafe {
        msg_send![
            allocated,
            initWithWindows: &*windows,
            spaceID: space.0
        ]
    };
    // Initializers follow the Objective-C ownership convention: a nil result
    // has already consumed the allocated receiver.
    let Some(operation) = (unsafe { Retained::from_raw(operation) }) else {
        return Err("move operation initialization failed".into());
    };
    let perform: unsafe extern "C" fn(*mut AnyObject) -> i64 =
        unsafe { std::mem::transmute(dispatcher) };
    let _ = unsafe { perform(&*operation as *const AnyObject as *mut AnyObject) };
    Ok(())
}

const MACH_HEADER_64_SIZE: usize = 32;
const SEGMENT_COMMAND_64_SIZE: usize = 72;
const SYMTAB_COMMAND_SIZE: usize = 24;
const NLIST_64_SIZE: usize = 16;
const MAX_LOAD_COMMANDS_SIZE: usize = 16 * 1024 * 1024;
const MH_MAGIC_64: u32 = 0xfeed_facf;
const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;
const VM_PROT_EXECUTE: u32 = 0x4;
const N_STAB: u8 = 0xe0;
const N_TYPE: u8 = 0x0e;
const N_SECT: u8 = 0x0e;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LinkeditSegment {
    vmaddr: u64,
    vmsize: u64,
    fileoff: u64,
    filesize: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SymbolTable {
    symoff: u32,
    nsyms: u32,
    stroff: u32,
    strsize: u32,
}

#[derive(Debug, PartialEq, Eq)]
struct MachoMetadata {
    linkedit: LinkeditSegment,
    symtab: SymbolTable,
    executable_ranges: Vec<(u64, u64)>,
}

#[allow(deprecated)]
fn macho_symbol(image_suffix: &str, wanted_symbol: &str) -> Option<*mut c_void> {
    unsafe {
        for index in 0..libc::_dyld_image_count() {
            let image_name = libc::_dyld_get_image_name(index);
            if image_name.is_null() {
                continue;
            }
            let image_name = CStr::from_ptr(image_name as *const c_char).to_string_lossy();
            if !image_name.contains(image_suffix) {
                continue;
            }
            let header = libc::_dyld_get_image_header(index) as *const u8;
            if header.is_null() {
                continue;
            }
            let header_prefix = std::slice::from_raw_parts(header, MACH_HEADER_64_SIZE);
            let commands_size = read_u32(header_prefix, 20)? as usize;
            if commands_size > MAX_LOAD_COMMANDS_SIZE {
                continue;
            }
            let image_size = MACH_HEADER_64_SIZE.checked_add(commands_size)?;
            let image = std::slice::from_raw_parts(header, image_size);
            let metadata = parse_macho_metadata(image)?;
            let slide = libc::_dyld_get_image_vmaddr_slide(index);
            let linkedit_start = add_slide(metadata.linkedit.vmaddr, slide)?;
            let linkedit_size = usize::try_from(metadata.linkedit.filesize).ok()?;
            if linkedit_start == 0 || linkedit_size == 0 {
                continue;
            }
            let linkedit = std::slice::from_raw_parts(linkedit_start as *const u8, linkedit_size);
            let address = macho_symbol_from_image(image, linkedit, wanted_symbol.as_bytes())?;
            return Some(add_slide(address, slide)? as *mut c_void);
        }
    }
    None
}

fn add_slide(address: u64, slide: isize) -> Option<usize> {
    let address = usize::try_from(address).ok()?;
    if slide >= 0 {
        address.checked_add(slide as usize)
    } else {
        address.checked_sub(slide.unsigned_abs())
    }
}

fn parse_macho_metadata(image: &[u8]) -> Option<MachoMetadata> {
    if image.len() < MACH_HEADER_64_SIZE || read_u32(image, 0)? != MH_MAGIC_64 {
        return None;
    }
    let command_count = read_u32(image, 16)?;
    let commands_size = read_u32(image, 20)? as usize;
    let commands_end = MACH_HEADER_64_SIZE.checked_add(commands_size)?;
    if commands_end > image.len() || command_count as usize > commands_size / 8 {
        return None;
    }

    let mut linkedit = None;
    let mut symtab = None;
    let mut executable_ranges = Vec::new();
    let mut cursor = MACH_HEADER_64_SIZE;
    for _ in 0..command_count {
        let cmd = read_u32(image, cursor)?;
        let cmdsize = read_u32(image, cursor.checked_add(4)?)? as usize;
        let next = cursor.checked_add(cmdsize)?;
        if cmdsize < 8 || next > commands_end {
            return None;
        }
        let command = image.get(cursor..next)?;
        match cmd {
            LC_SEGMENT_64 => {
                if cmdsize < SEGMENT_COMMAND_64_SIZE {
                    return None;
                }
                let segment = parse_segment_command(command)?;
                segment.fileoff.checked_add(segment.filesize)?;
                if command[8..24].split(|byte| *byte == 0).next()? == b"__LINKEDIT"
                    && (segment.filesize > segment.vmsize || linkedit.replace(segment).is_some())
                {
                    return None;
                }
                let initprot = read_u32(command, 60)?;
                if initprot & VM_PROT_EXECUTE != 0 && segment.vmsize != 0 {
                    let end = segment.vmaddr.checked_add(segment.vmsize)?;
                    executable_ranges.push((segment.vmaddr, end));
                }
            }
            LC_SYMTAB => {
                if cmdsize < SYMTAB_COMMAND_SIZE {
                    return None;
                }
                let table = SymbolTable {
                    symoff: read_u32(command, 8)?,
                    nsyms: read_u32(command, 12)?,
                    stroff: read_u32(command, 16)?,
                    strsize: read_u32(command, 20)?,
                };
                if symtab.replace(table).is_some() {
                    return None;
                }
            }
            _ => {}
        }
        cursor = next;
    }
    if cursor != commands_end {
        return None;
    }
    Some(MachoMetadata {
        linkedit: linkedit?,
        symtab: symtab?,
        executable_ranges,
    })
}

fn parse_segment_command(command: &[u8]) -> Option<LinkeditSegment> {
    Some(LinkeditSegment {
        vmaddr: read_u64(command, 24)?,
        vmsize: read_u64(command, 32)?,
        fileoff: read_u64(command, 40)?,
        filesize: read_u64(command, 48)?,
    })
}

fn macho_symbol_from_image(image: &[u8], linkedit: &[u8], wanted_symbol: &[u8]) -> Option<u64> {
    let metadata = parse_macho_metadata(image)?;
    let linkedit_size = usize::try_from(metadata.linkedit.filesize).ok()?;
    if linkedit.len() < linkedit_size {
        return None;
    }
    let symtab = metadata.symtab;
    let symoff = u64::from(symtab.symoff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())?;
    let stroff = u64::from(symtab.stroff)
        .checked_sub(metadata.linkedit.fileoff)
        .and_then(|offset| usize::try_from(offset).ok())?;
    let symbols_size = (symtab.nsyms as usize).checked_mul(NLIST_64_SIZE)?;
    let symbols_end = symoff.checked_add(symbols_size)?;
    let strings_end = stroff.checked_add(symtab.strsize as usize)?;
    if symbols_end > linkedit_size || strings_end > linkedit_size {
        return None;
    }
    let symbols = linkedit.get(symoff..symbols_end)?;
    let strings = linkedit.get(stroff..strings_end)?;

    for index in 0..symtab.nsyms as usize {
        let offset = index.checked_mul(NLIST_64_SIZE)?;
        let entry = symbols.get(offset..offset.checked_add(NLIST_64_SIZE)?)?;
        let n_strx = read_u32(entry, 0)? as usize;
        let n_type = *entry.get(4)?;
        let n_sect = *entry.get(5)?;
        let n_value = read_u64(entry, 8)?;
        if n_type & N_STAB != 0
            || n_type & N_TYPE != N_SECT
            || n_sect == 0
            || !metadata
                .executable_ranges
                .iter()
                .any(|(start, end)| *start <= n_value && n_value < *end)
            || n_strx >= strings.len()
        {
            continue;
        }
        let name = strings.get(n_strx..)?;
        let name_end = name.iter().position(|byte| *byte == 0)?;
        if &name[..name_end] == wanted_symbol {
            return Some(n_value);
        }
    }
    None
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    Some(u32::from_ne_bytes(bytes.get(offset..end)?.try_into().ok()?))
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    Some(u64::from_ne_bytes(bytes.get(offset..end)?.try_into().ok()?))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    struct FixtureSegment<'a> {
        name: &'a [u8],
        vmaddr: u64,
        vmsize: u64,
        fileoff: u64,
        filesize: u64,
        initprot: u32,
    }

    const TEXT_CMD: usize = 32;
    const LINKEDIT_CMD: usize = 104;
    const SYMTAB_CMD: usize = 176;
    const IMAGE_SIZE: usize = 200;
    const LINKEDIT_FILEOFF: u64 = 0x200;
    const LINKEDIT_SIZE: usize = 0x100;
    const STRINGS_OFFSET: usize = 0x20;
    const STRINGS_SIZE: usize = 0x40;
    const WANTED_STRX: u32 = 16;
    const WANTED_ADDRESS: u64 = 0x1100;

    #[test]
    fn accepts_valid_synthetic_macho_symbol() {
        let (image, linkedit) = valid_fixture();

        assert_eq!(
            macho_symbol_from_image(&image, &linkedit, b"wanted"),
            Some(WANTED_ADDRESS)
        );
    }

    #[test]
    fn rejects_macho_with_command_table_past_header_slice() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, 20, IMAGE_SIZE as u32);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_zero_length_load_command() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, TEXT_CMD + 4, 0);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_linkedit_file_larger_than_mapping() {
        let (mut image, linkedit) = valid_fixture();
        write_u64(&mut image, LINKEDIT_CMD + 48, 0x300);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_table_outside_linkedit() {
        let (mut image, linkedit) = valid_fixture();
        write_u32(&mut image, SYMTAB_CMD + 8, 0x400);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_name_outside_string_table() {
        let (image, mut linkedit) = valid_fixture();
        write_u32(&mut linkedit, 16, STRINGS_SIZE as u32);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_address_outside_executable_segment() {
        let (image, mut linkedit) = valid_fixture();
        write_u64(&mut linkedit, 24, 0x9000);

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn rejects_symbol_without_section_type() {
        let (image, mut linkedit) = valid_fixture();
        linkedit[20] = 0x01;

        assert_eq!(macho_symbol_from_image(&image, &linkedit, b"wanted"), None);
    }

    #[test]
    fn bridged_move_initializer_has_expected_abi() {
        let Some(class) = AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation") else {
            return;
        };
        let initializer = class
            .instance_method(objc2::sel!(initWithWindows:spaceID:))
            .expect("bridged move initializer must exist");
        let encoding = unsafe {
            objc2::ffi::method_getTypeEncoding(initializer as *const objc2::runtime::Method)
        };
        assert!(!encoding.is_null());
        assert_eq!(
            unsafe { CStr::from_ptr(encoding) }.to_bytes(),
            b"@32@0:8@16Q24"
        );
    }

    #[test]
    fn loaded_skylight_exposes_bridged_move_dispatcher() {
        if AnyClass::get(c"SLSBridgedMoveWindowsToManagedSpaceOperation").is_none() {
            return;
        }
        assert!(
            macho_symbol(
                "/System/Library/PrivateFrameworks/SkyLight.framework",
                BRIDGED_MOVE_DISPATCHER,
            )
            .is_some()
        );
    }

    #[test]
    fn successful_bridged_move_does_not_try_legacy_fallback() {
        let legacy_called = Cell::new(false);

        let outcome = dispatch_window_space_move(
            || Ok(()),
            || {
                legacy_called.set(true);
                true
            },
        );

        assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
        assert!(!legacy_called.get());
    }

    #[test]
    fn failed_bridged_move_uses_legacy_fallback() {
        let outcome = dispatch_window_space_move(|| Err("bridge unavailable".into()), || true);

        assert_eq!(outcome, WindowSpaceMoveOutcome::Dispatched);
    }

    #[test]
    fn unavailable_bridge_and_legacy_symbol_is_unsupported() {
        let outcome = dispatch_window_space_move(|| Err("bridge unavailable".into()), || false);

        assert_eq!(outcome, WindowSpaceMoveOutcome::Unsupported);
    }

    fn valid_fixture() -> (Vec<u8>, Vec<u8>) {
        let mut image = vec![0; IMAGE_SIZE];
        write_u32(&mut image, 0, MH_MAGIC_64);
        write_u32(&mut image, 16, 3);
        write_u32(&mut image, 20, (IMAGE_SIZE - MACH_HEADER_64_SIZE) as u32);
        write_segment(
            &mut image,
            TEXT_CMD,
            FixtureSegment {
                name: b"__TEXT",
                vmaddr: 0x1000,
                vmsize: 0x1000,
                fileoff: 0,
                filesize: 0,
                initprot: 5,
            },
        );
        write_segment(
            &mut image,
            LINKEDIT_CMD,
            FixtureSegment {
                name: b"__LINKEDIT",
                vmaddr: 0x5000,
                vmsize: 0x200,
                fileoff: LINKEDIT_FILEOFF,
                filesize: LINKEDIT_SIZE as u64,
                initprot: 1,
            },
        );
        write_u32(&mut image, SYMTAB_CMD, LC_SYMTAB);
        write_u32(&mut image, SYMTAB_CMD + 4, SYMTAB_COMMAND_SIZE as u32);
        write_u32(&mut image, SYMTAB_CMD + 8, LINKEDIT_FILEOFF as u32);
        write_u32(&mut image, SYMTAB_CMD + 12, 2);
        write_u32(
            &mut image,
            SYMTAB_CMD + 16,
            (LINKEDIT_FILEOFF + STRINGS_OFFSET as u64) as u32,
        );
        write_u32(&mut image, SYMTAB_CMD + 20, STRINGS_SIZE as u32);

        let mut linkedit = vec![0; LINKEDIT_SIZE];
        write_u32(&mut linkedit, 0, 1);
        write_u64(&mut linkedit, 8, 0);
        write_u32(&mut linkedit, NLIST_64_SIZE, WANTED_STRX);
        linkedit[NLIST_64_SIZE + 4] = 0x0f;
        linkedit[NLIST_64_SIZE + 5] = 1;
        write_u64(&mut linkedit, NLIST_64_SIZE + 8, WANTED_ADDRESS);
        let strings = b"\0not_a_function\0wanted\0";
        linkedit[STRINGS_OFFSET..STRINGS_OFFSET + strings.len()].copy_from_slice(strings);
        (image, linkedit)
    }

    fn write_segment(image: &mut [u8], offset: usize, segment: FixtureSegment<'_>) {
        write_u32(image, offset, LC_SEGMENT_64);
        write_u32(image, offset + 4, SEGMENT_COMMAND_64_SIZE as u32);
        image[offset + 8..offset + 8 + segment.name.len()].copy_from_slice(segment.name);
        write_u64(image, offset + 24, segment.vmaddr);
        write_u64(image, offset + 32, segment.vmsize);
        write_u64(image, offset + 40, segment.fileoff);
        write_u64(image, offset + 48, segment.filesize);
        write_u32(image, offset + 60, segment.initprot);
    }

    fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
    }

    fn write_u64(bytes: &mut [u8], offset: usize, value: u64) {
        bytes[offset..offset + 8].copy_from_slice(&value.to_ne_bytes());
    }
}
