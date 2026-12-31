use super::attributes::{
    boolean_attribute, copy_attribute, frame, is_attribute_settable, size_attribute_outcome,
    string_attribute, window_id_of,
};
use super::element::{MESSAGING_TIMEOUT_SECONDS, accessibility_granted};
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFMutableData, CFRetained};
use slat_platform_api::legacy::{OffSpaceWindowFacts, ProcessId, ReadError, WindowId};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long one off-Space remote-token scan may run before it gives up.
///
/// A window that belongs to a Space no display currently shows is absent from
/// `AXWindows`, so finding its element means probing element ids one by one.
/// Measured cost is 18–37 ms for a real window and 0.5–1.8 s for a full miss;
/// AltTab applies the same 250 ms per-application ceiling. The quit path has a
/// 30 s local-RPC timeout, so this bound keeps one unresolvable window from
/// eating it.
pub(crate) const REMOTE_SCAN_BUDGET: Duration = Duration::from_millis(250);

/// Highest element id the remote-token scan probes.
///
/// The token carries a 64-bit element id; macOS 27 answers for ids up to
/// `0x7ffe`, which is the range yabai and AltTab scan.
pub(crate) const REMOTE_ELEMENT_ID_LIMIT: u64 = 0x7ffe;

/// The `coco` marker every remote token carries at offset 8.
const REMOTE_TOKEN_MAGIC: u32 = 0x636f_636f;
/// Token size: pid (4) + unused (4) + marker (4) + element id (8).
const REMOTE_TOKEN_LENGTH: usize = 0x14;
const REMOTE_TOKEN_ELEMENT_ID_OFFSET: usize = 0x0c;

/// Element ids already found by a scan, per `(pid, CGWindowID)`.
///
/// A restore pass can attempt the same window several times (bounded retries)
/// and a full scan is the expensive part. Element ids are stable for the life
/// of a window and every reuse still proves identity through
/// [`window_id_of`], so a stale entry costs one failed probe, never a wrong
/// element. The map is capped so a long-lived daemon cannot grow it without
/// bound.
static REMOTE_ELEMENT_IDS: Mutex<BTreeMap<(i32, u32), u64>> = Mutex::new(BTreeMap::new());
pub(super) const REMOTE_ELEMENT_ID_CACHE_LIMIT: usize = 256;

/// `_AXUIElementCreateWithRemoteToken(CFDataRef) -> AXUIElementRef`.
type CreateWithRemoteToken = unsafe extern "C" fn(*const c_void) -> *mut c_void;

/// The private entry point, resolved once per process.
///
/// It is present on macOS 27 and used in production by yabai and AltTab, but
/// it is not documented, so a missing symbol is a normal answer: the caller
/// keeps the old "cannot locate" behaviour instead of failing to start.
fn create_with_remote_token() -> Option<CreateWithRemoteToken> {
    static SYMBOL: OnceLock<Option<CreateWithRemoteToken>> = OnceLock::new();
    *SYMBOL.get_or_init(|| {
        // SAFETY: RTLD_DEFAULT plus a NUL-terminated symbol name is the
        // documented `dlsym` contract; the cast is only used when non-null.
        let pointer = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"_AXUIElementCreateWithRemoteToken".as_ptr(),
            )
        };
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute::<*mut c_void, CreateWithRemoteToken>(pointer) })
        }
    })
}

/// Locate one window's AX element when `AXWindows` cannot enumerate it.
///
/// `AXWindows` describes only the windows of the Space each display currently
/// shows. A window that belongs to a background Space is missing from that
/// list even though the window still exists and accepts `AXPosition` /
/// `AXSize` writes (measured: CG bounds change, the application's `NSWindow`
/// follows, Space membership is unchanged and the Space is never switched; see
/// `.scratch/offspace-move/report.md`).
///
/// The private `_AXUIElementCreateWithRemoteToken` entry point builds an
/// element from a `pid` + element-id token. This scans token ids, matches the
/// resolved CGWindowID with the local `_AXUIElementGetWindow`, and validates
/// that the element is really an `AXWindow`. Bounded by
/// [`REMOTE_ELEMENT_ID_LIMIT`] and [`REMOTE_SCAN_BUDGET`]; the most recent hit
/// is cached so a restore retry probes one id instead of rescanning.
///
/// A missing symbol or an exhausted scan answers `None`; a timeout is an error.
/// Neither is treated as "the window is gone" by the caller.
pub(crate) fn locate_window_remotely(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let Some(create) = create_with_remote_token() else {
        return Ok(None);
    };
    probe_cached_remote(
        cached_remote_element_id(pid, window_id),
        |element_id| remote_element(create, pid, element_id, window_id),
        || forget_remote_element_id(pid, window_id),
        || {
            let Some(token) = remote_token(pid, 0) else {
                return Err(ReadError::Platform(
                    "the off-Space AX token could not be allocated".into(),
                ));
            };
            let bytes = CFMutableData::mutable_byte_ptr(Some(&*token));
            if bytes.is_null() {
                return Err(ReadError::Platform(
                    "the off-Space AX token has no mutable bytes".into(),
                ));
            }
            scan_remote_candidates(
                Instant::now() + REMOTE_SCAN_BUDGET,
                window_id,
                |element_id| {
                    // SAFETY: `bytes` points at the token's 0x14 mutable bytes and
                    // the element-id field is in range. The token is not read from
                    // Rust while the C function runs.
                    unsafe {
                        ptr::copy_nonoverlapping(
                            element_id.to_ne_bytes().as_ptr(),
                            bytes.add(REMOTE_TOKEN_ELEMENT_ID_OFFSET),
                            8,
                        );
                    }
                    let Some(element) = created_remote_element(create, &token) else {
                        return Ok(None);
                    };
                    // Identity is the local `_AXUIElementGetWindow`; only a
                    // candidate that resolves to the requested window pays for the
                    // role read below, and a single unreadable candidate (for
                    // example `AXErrorIllegalArgument` from an illegal element id)
                    // is skipped instead of ending the whole scan.
                    let matched = classify_candidate_probe(|| {
                        if window_id_of(&element)? != Some(window_id) {
                            return Ok(false);
                        }
                        bound_window_messaging_timeout(&element);
                        is_window_role(&element)
                    })?;
                    if matched {
                        remember_remote_element_id(pid, window_id, element_id);
                        Ok(Some(element))
                    } else {
                        Ok(None)
                    }
                },
            )
        },
    )
}

/// Probe one cached element id, falling back to a full scan when the cache is
/// missing or stale. Only an accessibility denial is fatal; any other probe
/// error forgets the stale id and lets the scan find the window again.
pub(super) fn probe_cached_remote<T>(
    cached: Option<u64>,
    mut probe_cached: impl FnMut(u64) -> Result<Option<T>, ReadError>,
    mut forget: impl FnMut(),
    scan: impl FnOnce() -> Result<Option<T>, ReadError>,
) -> Result<Option<T>, ReadError> {
    let mut cached_error = None;
    if let Some(element_id) = cached {
        match probe_cached(element_id) {
            Ok(Some(hit)) => return Ok(Some(hit)),
            Ok(None) => forget(),
            Err(ReadError::AccessibilityDenied) => return Err(ReadError::AccessibilityDenied),
            Err(error) => {
                forget();
                cached_error = Some(error);
            }
        }
    }
    match scan()? {
        Some(hit) => Ok(Some(hit)),
        None => match cached_error {
            Some(error) => Err(error),
            None => Ok(None),
        },
    }
}

/// Walk candidate element ids within `deadline`, skipping candidates whose
/// probe reports an ordinary read failure so a later candidate can still hit.
/// Accessibility denial aborts immediately because every later candidate
/// would fail the same way; when nothing matches, the first read failure is
/// returned rather than reported as an absent window.
pub(super) fn scan_remote_candidates<T>(
    deadline: Instant,
    window_id: WindowId,
    mut probe: impl FnMut(u64) -> Result<Option<T>, ReadError>,
) -> Result<Option<T>, ReadError> {
    let mut first_error = None;
    for element_id in 0..=REMOTE_ELEMENT_ID_LIMIT {
        if Instant::now() >= deadline {
            return Err(ReadError::Timeout(format!(
                "off-Space AX scan for window #{}",
                window_id.0
            )));
        }
        match probe(element_id) {
            Ok(Some(hit)) => return Ok(Some(hit)),
            Ok(None) => {}
            Err(ReadError::AccessibilityDenied) => return Err(ReadError::AccessibilityDenied),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

/// A single candidate that cannot be read is not the requested window; only
/// accessibility denial is fatal.
pub(super) fn classify_candidate_probe(
    probe: impl FnOnce() -> Result<bool, ReadError>,
) -> Result<bool, ReadError> {
    match probe() {
        Err(ReadError::AccessibilityDenied) => Err(ReadError::AccessibilityDenied),
        Err(_) => Ok(false),
        Ok(matched) => Ok(matched),
    }
}

/// Build a 20-byte remote token for one `(pid, element id)` pair.
pub(super) fn remote_token(pid: ProcessId, element_id: u64) -> Option<CFRetained<CFMutableData>> {
    let token = CFMutableData::new(None, REMOTE_TOKEN_LENGTH as isize)?;
    CFMutableData::set_length(Some(&*token), REMOTE_TOKEN_LENGTH as isize);
    let bytes = CFMutableData::mutable_byte_ptr(Some(&*token));
    if bytes.is_null() {
        return None;
    }
    // SAFETY: the buffer is exactly REMOTE_TOKEN_LENGTH bytes; each copy fits
    // in the field it targets.
    unsafe {
        ptr::write_bytes(bytes, 0, REMOTE_TOKEN_LENGTH);
        ptr::copy_nonoverlapping(pid.0.to_ne_bytes().as_ptr(), bytes, 4);
        ptr::copy_nonoverlapping(REMOTE_TOKEN_MAGIC.to_ne_bytes().as_ptr(), bytes.add(8), 4);
        ptr::copy_nonoverlapping(
            element_id.to_ne_bytes().as_ptr(),
            bytes.add(REMOTE_TOKEN_ELEMENT_ID_OFFSET),
            8,
        );
    }
    Some(token)
}

/// Ask the private entry point for one element. `None` means the token named
/// no element.
fn created_remote_element(
    create: CreateWithRemoteToken,
    token: &CFRetained<CFMutableData>,
) -> Option<CFRetained<AXUIElement>> {
    let pointer = unsafe { create(CFRetained::as_ptr(token).as_ptr().cast::<c_void>()) };
    let pointer = NonNull::new(pointer)?.cast::<AXUIElement>();
    // SAFETY: `_AXUIElementCreateWithRemoteToken` returns a +1 retained
    // AXUIElementRef, which is exactly what `CFRetained::from_raw` takes.
    Some(unsafe { CFRetained::from_raw(pointer) })
}

fn remote_element(
    create: CreateWithRemoteToken,
    pid: ProcessId,
    element_id: u64,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    let Some(token) = remote_token(pid, element_id) else {
        return Ok(None);
    };
    let Some(element) = created_remote_element(create, &token) else {
        return Ok(None);
    };
    if window_id_of(&element)? != Some(window_id) {
        return Ok(None);
    }
    bound_window_messaging_timeout(&element);
    Ok(is_window_role(&element)?.then_some(element))
}

/// The remote element is created without the timeout `application_element`
/// applies, so bound the reads and writes that follow it.
fn bound_window_messaging_timeout(element: &AXUIElement) {
    // SAFETY: setting the messaging timeout on a live AX element is a plain
    // property write.
    unsafe {
        let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
    }
}

/// The scan only accepts a real window element, the same check yabai applies.
fn is_window_role(element: &AXUIElement) -> Result<bool, ReadError> {
    string_attribute(element, "AXRole").map(|role| role.as_deref() == Some("AXWindow"))
}

fn cached_remote_element_id(pid: ProcessId, window_id: WindowId) -> Option<u64> {
    REMOTE_ELEMENT_IDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(pid.0, window_id.0))
        .copied()
}

fn remember_remote_element_id(pid: ProcessId, window_id: WindowId, element_id: u64) {
    let mut cache = REMOTE_ELEMENT_IDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (pid.0, window_id.0);
    if cache.len() >= REMOTE_ELEMENT_ID_CACHE_LIMIT && !cache.contains_key(&key) {
        cache.clear();
    }
    cache.insert(key, element_id);
}

fn forget_remote_element_id(pid: ProcessId, window_id: WindowId) {
    REMOTE_ELEMENT_IDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(pid.0, window_id.0));
}

/// Read the core AX facts of one off-Space window through the bounded remote
/// locator, reusing its `(pid, CGWindowID)` element-id cache and scan budget.
pub(crate) fn read_off_space_window_facts(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<OffSpaceWindowFacts>, ReadError> {
    let Some(element) = locate_window_remotely(pid, window_id)? else {
        return Ok(None);
    };
    let min_size =
        super::limits::apply_attribute_read(size_attribute_outcome(&element, "AXMinSize"))?;
    let max_size =
        super::limits::apply_attribute_read(size_attribute_outcome(&element, "AXMaxSize"))?;
    Ok(Some(OffSpaceWindowFacts {
        role: string_attribute(&element, "AXRole")?,
        subrole: string_attribute(&element, "AXSubrole")?,
        min_size,
        max_size,
        title: string_attribute(&element, "AXTitle")?.filter(|title| !title.is_empty()),
        frame: frame(&element),
        has_titlebar: copy_attribute(&element, "AXCloseButton")?.is_some(),
        is_resizable: is_attribute_settable(&element, "AXSize")?,
        is_minimized: boolean_attribute(&element, "AXMinimized")?.unwrap_or(false),
        is_full_screen: boolean_attribute(&element, "AXFullScreen")?.unwrap_or(false),
    }))
}
