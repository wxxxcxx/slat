use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFMutableData, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSSize};
use spool_domain::{
    ControlAvailability, LiveWindow, ProcessId, ReadError, Rect, StandInControlCapabilities,
    Window, WindowControlState, WindowId, WindowLimits, WindowLimitsAvailability, WindowWriteError,
};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const MESSAGING_TIMEOUT_SECONDS: f32 = 0.5;

/// Title-bar control presses get a much tighter ceiling than ordinary reads.
///
/// A real `AXPress` on `AXMinimizeButton` waits for the whole Dock animation
/// (552–575 ms measured on three real application windows; see
/// `/tmp/minverify/REPORT.md`). The 426 µs figure in the AX survey was a
/// no-op press on an already-minimized window. A 75 ms ceiling keeps a
/// fallback press from freezing the caller for half a second; a timeout is
/// reported as an ineffective control and is never retried.
const CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS: f32 = 0.075;

/// Serializes the enhanced-UI frame protocol per application.
///
/// `AXEnhancedUserInterface` is a property of one application element, so two
/// applications' protocols are independent: restore moves different
/// applications from different threads (the Accessibility request still runs on
/// that application's main thread), and a process-wide lock would serialize
/// work that the system already runs concurrently. Windows of the same
/// application must stay serialized, because each protocol reads the attribute,
/// turns it off, writes, and restores it; two overlapping protocols would
/// observe each other's temporary value and could leave the attribute off.
static ENHANCED_UI_WRITE_LOCKS: Mutex<BTreeMap<ProcessId, Arc<Mutex<()>>>> =
    Mutex::new(BTreeMap::new());

fn enhanced_ui_write_lock(pid: ProcessId) -> Arc<Mutex<()>> {
    let mut locks = ENHANCED_UI_WRITE_LOCKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(locks.entry(pid).or_default())
}

const AVAILABILITY_UNKNOWN: u8 = 0;
const AVAILABILITY_AVAILABLE: u8 = 1;
const AVAILABILITY_UNSUPPORTED: u8 = 2;

/// Process-wide memory of whether one optional AX attribute can answer.
///
/// `AXMinSize` / `AXMaxSize` are absent from every macOS 27 window element the
/// AX survey probed (five applications, ten reads per attribute wherever a
/// window was reachable, none among the 28–29 advertised attribute names; see
/// `.scratch/ax-api-survey/ax-limits-availability.md`). Accessibility reports
/// that as `kAXErrorAttributeUnsupported` (-25205), a property of the element
/// type rather than of one window: no later window can answer either. Paying
/// that discovery once per process instead of once per window per snapshot
/// generation is the whole point of this cache.
///
/// Only an explicit `AttributeUnsupported` answer is remembered as
/// unsupported. A timeout or a permission denial leaves the attribute unknown
/// so the next read retries, and any answered read records `Available`; every
/// later window is still read because the value is per-window.
#[derive(Debug)]
pub(crate) struct AttributeAvailabilityCache {
    state: AtomicU8,
}

impl AttributeAvailabilityCache {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(AVAILABILITY_UNKNOWN),
        }
    }

    pub(crate) fn state(&self) -> AttributeAvailability {
        match self.state.load(Ordering::Relaxed) {
            AVAILABILITY_AVAILABLE => AttributeAvailability::Available,
            AVAILABILITY_UNSUPPORTED => AttributeAvailability::Unsupported,
            _ => AttributeAvailability::Unknown,
        }
    }

    /// Read through the cache.
    ///
    /// While support is unknown this runs `read` once and remembers the
    /// conclusion; afterwards an unsupported attribute costs no AX round trip
    /// at all. Two threads racing the first probe can both read, but the
    /// conclusion they store is the same, so the cost is bounded and the state
    /// never regresses.
    fn read<T>(&self, read: &mut impl FnMut() -> AttributeRead<T>) -> Result<Option<T>, ReadError> {
        match self.state() {
            AttributeAvailability::Unsupported => Ok(None),
            AttributeAvailability::Available => apply_attribute_read(read()),
            AttributeAvailability::Unknown => {
                let outcome = read();
                match &outcome {
                    AttributeRead::Read(_) => {
                        self.state.store(AVAILABILITY_AVAILABLE, Ordering::Relaxed)
                    }
                    AttributeRead::Unsupported => self
                        .state
                        .store(AVAILABILITY_UNSUPPORTED, Ordering::Relaxed),
                    // An unreadable attempt says nothing about support, so the
                    // next read probes again instead of skipping forever.
                    AttributeRead::Failed(_) => {}
                }
                apply_attribute_read(outcome)
            }
        }
    }
}

/// A process-wide cache shared by every window and every `SystemDesktop`.
static MIN_SIZE_AVAILABILITY: AttributeAvailabilityCache = AttributeAvailabilityCache::new();
static MAX_SIZE_AVAILABILITY: AttributeAvailabilityCache = AttributeAvailabilityCache::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttributeAvailability {
    Unknown,
    Available,
    Unsupported,
}

/// One attempt to read an optional AX attribute.
#[derive(Debug)]
enum AttributeRead<T> {
    /// Accessibility answered. `None` is a legitimate `kAXErrorNoValue`.
    Read(Option<T>),
    /// `kAXErrorAttributeUnsupported`: this element type does not have it.
    Unsupported,
    /// The read failed for a reason that may clear; retry on a later read.
    Failed(ReadError),
}

fn apply_attribute_read<T>(outcome: AttributeRead<T>) -> Result<Option<T>, ReadError> {
    match outcome {
        AttributeRead::Read(value) => Ok(value),
        AttributeRead::Unsupported => Ok(None),
        AttributeRead::Failed(error) => Err(error),
    }
}

/// Whether Accessibility can report window size limits at all on this host.
///
/// Both attributes must have concluded `Unsupported` before the answer is
/// [`WindowLimitsAvailability::WindowServerOnly`]; one supported attribute still
/// makes Accessibility a source.
pub(crate) fn window_limits_availability() -> WindowLimitsAvailability {
    combine_window_limits_availability(MIN_SIZE_AVAILABILITY.state(), MAX_SIZE_AVAILABILITY.state())
}

fn combine_window_limits_availability(
    min: AttributeAvailability,
    max: AttributeAvailability,
) -> WindowLimitsAvailability {
    match (min, max) {
        (AttributeAvailability::Unsupported, AttributeAvailability::Unsupported) => {
            WindowLimitsAvailability::WindowServerOnly
        }
        (AttributeAvailability::Available, _) | (_, AttributeAvailability::Available) => {
            WindowLimitsAvailability::Accessibility
        }
        _ => WindowLimitsAvailability::Unknown,
    }
}

unsafe extern "C" {
    fn _AXUIElementGetWindow(element: &AXUIElement, window_id: *mut u32) -> AXError;
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AXWindowFacts {
    pub frame: Option<Rect>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    pub identifier: Option<String>,
    pub has_titlebar: bool,
    pub min_width: Option<f64>,
    pub min_height: Option<f64>,
    pub max_width: Option<f64>,
    pub max_height: Option<f64>,
    pub min_width_known: bool,
    pub min_height_known: bool,
    pub max_width_known: bool,
    pub max_height_known: bool,
    pub is_movable: bool,
    pub is_resizable: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
}

pub(crate) fn accessibility_granted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// One window's Accessibility handle, as the snapshot reads it.
pub(crate) type WindowElement = CFRetained<AXUIElement>;

/// The default Accessibility messaging ceiling for one read.
pub(crate) fn default_messaging_timeout() -> Duration {
    Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS)
}

pub(crate) fn application_element(pid: ProcessId) -> CFRetained<AXUIElement> {
    application_element_with_timeout(pid, MESSAGING_TIMEOUT_SECONDS)
}

/// [`application_element`] with an explicit messaging ceiling.
///
/// The snapshot generation passes its remaining budget so one application that
/// never answers cannot hold a whole generation for the default 500 ms. The
/// ceiling never exceeds [`MESSAGING_TIMEOUT_SECONDS`]: a budget is a cap, not
/// a reason to wait longer than the normal path would.
pub(crate) fn application_element_with_timeout(
    pid: ProcessId,
    timeout: f32,
) -> CFRetained<AXUIElement> {
    let element = unsafe { AXUIElement::new_application(pid.0) };
    unsafe {
        let _ = element.set_messaging_timeout(timeout.clamp(0.001, MESSAGING_TIMEOUT_SECONDS));
    }
    element
}

/// Turn a capture budget into an Accessibility messaging ceiling.
fn bounded_messaging_timeout(timeout: Duration) -> f32 {
    timeout
        .as_secs_f32()
        .clamp(0.001, MESSAGING_TIMEOUT_SECONDS)
}

/// Temporarily disables the undocumented enhanced-UI attribute around one
/// complete frame-write protocol. The attribute is advisory: unsupported or
/// unreadable applications continue through the normal AX path. A confirmed
/// restoration failure is surfaced after the frame operation completes.
pub(crate) fn with_enhanced_ui_disabled<T>(
    pid: ProcessId,
    operation: impl FnOnce() -> Result<T, WindowWriteError>,
) -> Result<T, WindowWriteError> {
    let lock = enhanced_ui_write_lock(pid);
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let application = application_element(pid);
    let original = boolean_attribute(&application, "AXEnhancedUserInterface")
        .ok()
        .flatten();
    let attempted = original == Some(true);
    if attempted {
        let _ = set_boolean(&application, "AXEnhancedUserInterface", false);
    }
    let operation_result = operation();
    let restored = if attempted {
        let restore_result = set_boolean(&application, "AXEnhancedUserInterface", true);
        let confirmed = boolean_attribute(&application, "AXEnhancedUserInterface")
            .ok()
            .flatten()
            == Some(true);
        if !confirmed {
            Some(restore_result.err().unwrap_or_else(|| {
                WindowWriteError::Platform(format!(
                    "AXEnhancedUserInterface restoration was not confirmed for pid {}",
                    pid.0
                ))
            }))
        } else {
            None
        }
    } else {
        None
    };
    match operation_result {
        Ok(value) => match restored {
            Some(error) => Err(error),
            None => Ok(value),
        },
        Err(error) => Err(error),
    }
}

pub(crate) fn set_application_hidden(pid: ProcessId, hidden: bool) -> Result<(), String> {
    let application = application_element(pid);
    if hidden {
        set_boolean(&application, "AXFrontmost", true).map_err(|error| error.to_string())?;
    }
    set_boolean(&application, "AXHidden", hidden).map_err(|error| error.to_string())
}

/// `AXHidden` within a capture budget.
///
/// `AXHidden` is an optional attribute: a timeout leaves the fact unknown and
/// the caller falls back to the AppKit answer instead of failing the read.
pub(crate) fn application_is_hidden_within(pid: ProcessId, timeout: Duration) -> Option<bool> {
    boolean_attribute(
        &application_element_with_timeout(pid, bounded_messaging_timeout(timeout)),
        "AXHidden",
    )
    .ok()
    .flatten()
}

pub(crate) fn window_elements(pid: ProcessId) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    window_elements_within(pid, Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS))
}

/// [`window_elements`] within a capture budget.
///
/// The application element and every window element carry the same ceiling, so
/// the window-id and fact reads that follow are bounded too.
pub(crate) fn window_elements_within(
    pid: ProcessId,
    timeout: Duration,
) -> Result<Vec<CFRetained<AXUIElement>>, ReadError> {
    let timeout = bounded_messaging_timeout(timeout);
    let application = application_element_with_timeout(pid, timeout);
    let Some(windows) = copy_attribute(&application, "AXWindows")? else {
        return Ok(Vec::new());
    };
    let windows = windows
        .downcast::<CFArray>()
        .map_err(|_| ReadError::Platform("AXWindows was not an array".into()))?;
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
    let mut output = Vec::with_capacity(windows.len());
    for index in 0..windows.len() {
        let Some(value) = windows.get(index) else {
            continue;
        };
        let Ok(element) = value.downcast::<AXUIElement>() else {
            continue;
        };
        unsafe {
            let _ = element.set_messaging_timeout(timeout);
        }
        output.push(element);
    }
    Ok(output)
}

pub(crate) fn locate_window(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let application = application_element(pid);
    // `AXWindows` is the active Space's on-screen subset, so an empty array is
    // not proof the window is gone: the window can be on another Space and
    // still be named by the focused/main-window attribute.
    let Some(windows) = copy_attribute(&application, "AXWindows")? else {
        return single_window_fallback(&application, window_id);
    };
    let Ok(windows) = windows.downcast::<CFArray>() else {
        return Err(ReadError::Platform("AXWindows was not an array".into()));
    };
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(windows) };
    if windows.is_empty() {
        return single_window_fallback(&application, window_id);
    }
    // One element's identifier read can answer `kAXErrorCannotComplete` while
    // the application is still processing a previous request (the probes issue
    // `AXRaise` / `AXMain` / `AXFocused` back to back). Aborting the whole
    // lookup on that one answer used to hide a perfectly readable target behind
    // an unrelated busy sibling, so an unreadable element is skipped exactly as
    // [`first_matching_candidate`] skips an unreadable fallback attribute: the
    // first read error is only the answer when no element matched, because a
    // failed read is not proof the window is absent (ADR-0032).
    let candidates = (0..windows.len()).filter_map(|index| {
        let value = windows.get(index)?;
        let element = value.downcast::<AXUIElement>().ok()?;
        unsafe {
            let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
        }
        Some(element)
    });
    first_matching_candidate(
        candidates.map(|element| Ok(Some(element))),
        |element| window_id_of(element),
        window_id,
    )
}

/// The window attributes that can still name one window while `AXWindows` is
/// empty. Focused first: that is the window the user is looking at.
const SINGLE_WINDOW_FALLBACK_ATTRIBUTES: [&str; 2] = ["AXFocusedWindow", "AXMainWindow"];

/// Recover one window's element when enumeration returned nothing.
///
/// This is deliberately a single-window fallback, never an enumeration
/// substitute: `AXFocusedWindow` / `AXMainWindow` name at most one window each,
/// and the caller must still prove identity through the resolved CGWindowID.
fn single_window_fallback(
    application: &AXUIElement,
    window_id: WindowId,
) -> Result<Option<CFRetained<AXUIElement>>, ReadError> {
    let candidates = SINGLE_WINDOW_FALLBACK_ATTRIBUTES.into_iter().map(|name| {
        let value = copy_attribute(application, name)?;
        Ok(value
            .and_then(|value| value.downcast::<AXUIElement>().ok())
            .inspect(|element| unsafe {
                let _ = element.set_messaging_timeout(MESSAGING_TIMEOUT_SECONDS);
            }))
    });
    first_matching_candidate(candidates, |element| window_id_of(element), window_id)
}

/// Pick the first candidate that resolves to `requested`, in order.
///
/// An unreadable candidate is skipped so a missing `AXFocusedWindow` cannot
/// hide a readable `AXMainWindow`; the first read error is only returned when
/// no candidate matched, because a failure to read is not proof the window is
/// absent (ADR-0032).
fn first_matching_candidate<T>(
    candidates: impl IntoIterator<Item = Result<Option<T>, ReadError>>,
    mut identity: impl FnMut(&T) -> Result<Option<WindowId>, ReadError>,
    requested: WindowId,
) -> Result<Option<T>, ReadError> {
    let mut first_error = None;
    for candidate in candidates {
        match candidate {
            Ok(Some(candidate)) => match identity(&candidate) {
                Ok(Some(window_id)) if window_id == requested => return Ok(Some(candidate)),
                Ok(_) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            },
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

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
const REMOTE_ELEMENT_ID_CACHE_LIMIT: usize = 256;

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
    if let Some(element_id) = cached_remote_element_id(pid, window_id)
        && let Some(element) = remote_element(create, pid, element_id, window_id)?
    {
        return Ok(Some(element));
    }
    // The cached id stopped naming this window (it was reused or closed).
    forget_remote_element_id(pid, window_id);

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
    let deadline = Instant::now() + REMOTE_SCAN_BUDGET;
    for element_id in 0..=REMOTE_ELEMENT_ID_LIMIT {
        if Instant::now() >= deadline {
            return Err(ReadError::Timeout(format!(
                "off-Space AX scan for window #{}",
                window_id.0
            )));
        }
        // SAFETY: `bytes` points at the token's 0x14 mutable bytes and the
        // element-id field is in range. The token is not read from Rust while
        // the C function runs.
        unsafe {
            ptr::copy_nonoverlapping(
                element_id.to_ne_bytes().as_ptr(),
                bytes.add(REMOTE_TOKEN_ELEMENT_ID_OFFSET),
                8,
            );
        }
        let Some(element) = created_remote_element(create, &token) else {
            continue;
        };
        // Identity is the local `_AXUIElementGetWindow`; only a candidate that
        // resolves to the requested window pays for the role read below, and
        // it carries the ordinary read ceiling so an unresponsive application
        // cannot hold the scan past its budget.
        if window_id_of(&element)? == Some(window_id) {
            bound_window_messaging_timeout(&element);
            if is_window_role(&element)? {
                remember_remote_element_id(pid, window_id, element_id);
                return Ok(Some(element));
            }
        }
    }
    Ok(None)
}

/// Build a 20-byte remote token for one `(pid, element id)` pair.
fn remote_token(pid: ProcessId, element_id: u64) -> Option<CFRetained<CFMutableData>> {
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

pub(crate) fn read_facts(element: &AXUIElement) -> Result<AXWindowFacts, ReadError> {
    // `AXMinSize` / `AXMaxSize` are unsupported on macOS 27 (see
    // `MIN_SIZE_AVAILABILITY`), so these two reads cost one probe per process
    // and then nothing. `AXIdentifier` deliberately stays a plain read:
    // `kAXErrorNoValue` (-25212) is a legitimate per-window answer, and some
    // applications (Ghostty, Terminal) do expose a value while others do not,
    // so caching a "no identifier" conclusion would break auxiliary-panel
    // detection for every other application.
    let min_size =
        MIN_SIZE_AVAILABILITY.read(&mut || size_attribute_outcome(element, "AXMinSize"))?;
    let max_size =
        MAX_SIZE_AVAILABILITY.read(&mut || size_attribute_outcome(element, "AXMaxSize"))?;
    Ok(AXWindowFacts {
        frame: frame(element),
        title: string_attribute(element, "AXTitle")?.filter(|title| !title.is_empty()),
        subrole: string_attribute(element, "AXSubrole")?,
        identifier: string_attribute(element, "AXIdentifier")?,
        has_titlebar: copy_attribute(element, "AXCloseButton")?.is_some(),
        min_width: min_size.map(|size| size.width).filter(|value| *value > 0.0),
        min_height: min_size
            .map(|size| size.height)
            .filter(|value| *value > 0.0),
        max_width: max_size
            .map(|size| size.width)
            .filter(|value| *value > 0.0 && *value < 50_000.0),
        max_height: max_size
            .map(|size| size.height)
            .filter(|value| *value > 0.0 && *value < 50_000.0),
        min_width_known: min_size.is_some(),
        min_height_known: min_size.is_some(),
        max_width_known: max_size.is_some(),
        max_height_known: max_size.is_some(),
        is_movable: is_attribute_settable(element, "AXPosition")?,
        is_resizable: is_attribute_settable(element, "AXSize")?,
        is_minimized: boolean_attribute(element, "AXMinimized")?.unwrap_or(false),
        is_full_screen: boolean_attribute(element, "AXFullScreen")?.unwrap_or(false),
    })
}

/// [`read_facts`] within a capture budget.
///
/// The ceiling is installed before the first attribute read. `read_facts`
/// propagates the first unreadable attribute, so an element that does not
/// answer costs at most two budget-sized calls instead of the default 500 ms
/// each.
pub(crate) fn read_facts_within(
    element: &AXUIElement,
    timeout: Duration,
) -> Result<AXWindowFacts, ReadError> {
    unsafe {
        let _ = element.set_messaging_timeout(bounded_messaging_timeout(timeout));
    }
    read_facts(element)
}

/// Where [`focused_window`] looks, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusSource {
    /// The AppKit frontmost application's own `AXFocusedWindow`.
    FrontmostApplication(ProcessId),
    /// The system-wide element's `AXFocusedApplication`, then its window.
    SystemWideApplication,
}

/// The focus sources to try, most reliable first.
///
/// The system-wide query is the documented route, and it was the only route
/// used before 2026-11-24. On that host it began answering
/// `kAXErrorCannotComplete` (-25204) on every attempt while the
/// per-application query of every one of the same processes still returned its
/// real window. AppKit names the frontmost application without Accessibility,
/// so it is the first source; the system-wide query stays as the fallback for
/// a machine where AppKit cannot name the application (no frontmost
/// application, or our own process is frontmost).
pub(crate) fn focus_sources(
    frontmost: Option<ProcessId>,
    own_process: ProcessId,
) -> Vec<FocusSource> {
    let mut sources = Vec::with_capacity(2);
    if let Some(pid) = frontmost.filter(|pid| pid.0 > 0 && *pid != own_process) {
        sources.push(FocusSource::FrontmostApplication(pid));
    }
    sources.push(FocusSource::SystemWideApplication);
    sources
}

/// Read the traffic-light capabilities of one window without pressing
/// anything.
///
/// A missing or non-element button attribute hides that control. A button that
/// exists must expose `AXPress` and `AXEnabled != false`; the minimize and
/// fullscreen controls additionally accept their settable window attribute as
/// a best-effort fallback, because some applications expose only that.
/// `AXZoomButton` is deliberately ignored: pressing it may zoom rather than
/// enter native full screen.
pub(crate) fn control_capabilities(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<StandInControlCapabilities>, ReadError> {
    let Some(window) = locate_window(pid, window_id)? else {
        return Ok(None);
    };
    Ok(Some(resolve_control_capabilities(
        button_availability(&window, "AXCloseButton")?,
        button_availability(&window, "AXMinimizeButton")?,
        button_availability(&window, "AXFullScreenButton")?,
        is_attribute_settable(&window, "AXMinimized")?,
        is_attribute_settable(&window, "AXFullScreen")?,
        boolean_attribute(&window, "AXFullScreen")?.unwrap_or(false),
    )))
}

/// Pure capability policy: a button element wins; otherwise the settable
/// window attribute is the best-effort fallback for minimize/fullscreen.
/// `AXZoomButton` is deliberately absent, because pressing it may zoom rather
/// than enter native full screen.
fn resolve_control_capabilities(
    close: ControlAvailability,
    minimize_button: ControlAvailability,
    fullscreen_button: ControlAvailability,
    minimized_settable: bool,
    fullscreen_settable: bool,
    is_full_screen: bool,
) -> StandInControlCapabilities {
    let minimize = if minimize_button.available {
        minimize_button
    } else if minimized_settable {
        ControlAvailability::available()
    } else {
        minimize_button
    };
    let fullscreen = if fullscreen_button.available {
        fullscreen_button
    } else if fullscreen_settable {
        ControlAvailability::available()
    } else {
        fullscreen_button
    };
    StandInControlCapabilities {
        close,
        minimize,
        fullscreen,
        is_full_screen,
    }
}

fn button_availability(
    window: &AXUIElement,
    attribute: &str,
) -> Result<ControlAvailability, ReadError> {
    button_availability_with_timeout(window, attribute, MESSAGING_TIMEOUT_SECONDS)
}

/// [`button_availability`] with an explicit ceiling for the button's own
/// `AXEnabled` / action reads, so the whole fallback path is bounded.
fn button_availability_with_timeout(
    window: &AXUIElement,
    attribute: &str,
    timeout: f32,
) -> Result<ControlAvailability, ReadError> {
    let Some(value) = copy_attribute(window, attribute)? else {
        return Ok(ControlAvailability::missing());
    };
    let Ok(button) = value.downcast::<AXUIElement>() else {
        return Ok(ControlAvailability::missing());
    };
    unsafe {
        let _ = button.set_messaging_timeout(timeout);
    }
    if !button_supports_press(&button)? {
        return Ok(ControlAvailability::missing());
    }
    let enabled = boolean_attribute(&button, "AXEnabled")?.unwrap_or(true);
    Ok(ControlAvailability {
        available: true,
        enabled,
    })
}

fn button_supports_press(button: &AXUIElement) -> Result<bool, ReadError> {
    let mut raw: *const CFArray = ptr::null();
    let error = unsafe { button.copy_action_names(NonNull::from(&mut raw)) };
    match error {
        AXError::Success => {
            let Some(pointer) = NonNull::new(raw as *mut CFArray) else {
                return Ok(false);
            };
            let names = unsafe { CFRetained::from_raw(pointer) };
            let names = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(names) };
            for index in 0..names.len() {
                let Some(name) = names.get(index) else {
                    continue;
                };
                if name
                    .downcast::<CFString>()
                    .is_ok_and(|name| name.to_string() == "AXPress")
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        AXError::NoValue | AXError::AttributeUnsupported | AXError::ActionUnsupported => Ok(false),
        AXError::APIDisabled => Err(ReadError::AccessibilityDenied),
        AXError::CannotComplete => Err(ReadError::Timeout("AX button actions".into())),
        other => Err(ax_error(other, "AX button actions")),
    }
}

/// The window the system considers focused.
///
/// Each source is read in order. The first source that answers wins; an
/// unreadable source is skipped, and the first error is returned only when
/// every source failed. A readable "this application has no focused window" is
/// an answer, not a failure: the next source would name the same application.
pub(crate) fn focused_window()
-> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    focused_window_within(Duration::from_secs_f32(MESSAGING_TIMEOUT_SECONDS))
}

/// [`focused_window`] within a capture budget.
///
/// Focus is one user-facing application, so it normally answers at once. The
/// ceiling exists so a hung frontmost application cannot outlive the capture
/// generation: when it does time out, the publisher keeps the previous focus
/// fact instead of adopting an unknown one.
pub(crate) fn focused_window_within(
    timeout: Duration,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    if !accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    let timeout = bounded_messaging_timeout(timeout);
    let own_process = ProcessId(std::process::id() as i32);
    let frontmost = crate::appkit::frontmost_application_pid().map(ProcessId);
    let mut first_error = None;
    for source in focus_sources(frontmost, own_process) {
        let result = match source {
            FocusSource::FrontmostApplication(pid) => {
                focused_window_of(&application_element_with_timeout(pid, timeout), timeout)
            }
            FocusSource::SystemWideApplication => system_wide_focused_window(timeout),
        };
        match result {
            Ok(Some(focused)) => return Ok(Some(focused)),
            Ok(None) => return Ok(None),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| {
        ReadError::Unavailable("no Accessibility focus source is available".into())
    }))
}

fn system_wide_focused_window(
    timeout: f32,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    let system = unsafe { AXUIElement::new_system_wide() };
    unsafe {
        let _ = system.set_messaging_timeout(timeout);
    }
    let Some(application) = copy_attribute(&system, "AXFocusedApplication")? else {
        return Ok(None);
    };
    let Ok(application) = application.downcast::<AXUIElement>() else {
        return Err(ReadError::Platform(
            "AXFocusedApplication was not an accessibility element".into(),
        ));
    };
    unsafe {
        let _ = application.set_messaging_timeout(timeout);
    }
    focused_window_of(&application, timeout)
}

fn focused_window_of(
    application: &AXUIElement,
    timeout: f32,
) -> Result<Option<(WindowId, ProcessId, CFRetained<AXUIElement>)>, ReadError> {
    let Some(window) = copy_attribute(application, "AXFocusedWindow")? else {
        return Ok(None);
    };
    let Ok(window) = window.downcast::<AXUIElement>() else {
        return Err(ReadError::Platform(
            "AXFocusedWindow was not an accessibility element".into(),
        ));
    };
    unsafe {
        let _ = window.set_messaging_timeout(timeout);
    }
    let Some(window_id) = window_id_of(&window)? else {
        return Ok(None);
    };
    let mut pid = 0_i32;
    let error = unsafe { AXUIElement::pid(&window, NonNull::from(&mut pid)) };
    if error != AXError::Success {
        return Err(ax_error(error, "reading the focused window PID"));
    }
    Ok(Some((window_id, ProcessId(pid), window)))
}

pub(crate) fn set_position(
    element: &AXUIElement,
    name: &str,
    origin: spool_domain::Point,
) -> Result<(), WindowWriteError> {
    let mut point = NSPoint::new(origin.x, origin.y);
    let value = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut point).cast()) }
        .ok_or_else(|| WindowWriteError::Platform("AXPosition could not be encoded".into()))?;
    set_attribute(element, name, value.into())
}

pub(crate) fn set_size(
    element: &AXUIElement,
    name: &str,
    size: spool_domain::Size,
) -> Result<(), WindowWriteError> {
    let mut ns_size = NSSize::new(size.width, size.height);
    let value = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut ns_size).cast()) }
        .ok_or_else(|| WindowWriteError::Platform("AXSize could not be encoded".into()))?;
    set_attribute(element, name, value.into())
}

pub(crate) fn set_boolean(
    element: &AXUIElement,
    name: &str,
    value: bool,
) -> Result<(), WindowWriteError> {
    let value: CFRetained<CFType> = CFBoolean::new(value).into();
    set_attribute(element, name, value)
}

/// Press one of the standard title-bar buttons exposed as a window attribute.
pub(crate) fn press_window_button(
    window: &AXUIElement,
    attribute: &str,
) -> Result<(), WindowWriteError> {
    press_window_button_with_timeout(window, attribute, MESSAGING_TIMEOUT_SECONDS)
}

/// [`press_window_button`] with an explicit Accessibility messaging timeout.
///
/// The timeout is set on the button element itself, so a press that waits for
/// an animation returns `kAXErrorCannotComplete` at the ceiling instead of
/// holding the caller.
fn press_window_button_with_timeout(
    window: &AXUIElement,
    attribute: &str,
    timeout: f32,
) -> Result<(), WindowWriteError> {
    let Some(value) = copy_attribute(window, attribute)
        .map_err(|error| WindowWriteError::Platform(error.to_string()))?
    else {
        return Err(WindowWriteError::Platform(format!(
            "window does not expose {attribute}"
        )));
    };
    let button = value.downcast::<AXUIElement>().map_err(|_| {
        WindowWriteError::Platform(format!("{attribute} was not an accessibility element"))
    })?;
    unsafe {
        let _ = button.set_messaging_timeout(timeout);
    }
    perform_action(&button, "AXPress")
}

/// The outcome of offering a control's title-bar button before its settable
/// window attribute.
#[derive(Debug)]
pub(crate) enum ControlButtonAttempt {
    /// The button was present, enabled, and accepted `AXPress`.
    Pressed,
    /// The button was never pressed because it is missing, disabled, or does
    /// not expose `AXPress`. The reason is kept for the fallback diagnostic.
    Unavailable(String),
    /// The button was pressed into a platform refusal.
    Refused(WindowWriteError),
}

/// Press a control's title-bar button when the window exposes it enabled.
///
/// The button is never the default path: writing the settable window attribute
/// costs well under a millisecond, while a real press waits for the system
/// animation. This is the bounded fallback, so its element gets the short
/// [`CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS`] ceiling. A missing, disabled,
/// or non-pressable button is reported as unavailable so the diagnostic can
/// name the stage.
pub(crate) fn press_window_control(window: &AXUIElement, attribute: &str) -> ControlButtonAttempt {
    resolve_button_attempt(
        attribute,
        button_availability_with_timeout(
            window,
            attribute,
            CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS,
        )
        .map_err(|error| error.to_string()),
        || {
            press_window_button_with_timeout(
                window,
                attribute,
                CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS,
            )
        },
    )
}

/// Pure half of [`press_window_control`]: decide from the read availability
/// whether the button may be pressed at all.
fn resolve_button_attempt(
    attribute: &str,
    availability: Result<ControlAvailability, String>,
    press: impl FnOnce() -> Result<(), WindowWriteError>,
) -> ControlButtonAttempt {
    match availability {
        Ok(availability) if availability.is_actionable() => match press() {
            Ok(()) => ControlButtonAttempt::Pressed,
            Err(error) => ControlButtonAttempt::Refused(error),
        },
        Ok(availability) => {
            ControlButtonAttempt::Unavailable(unavailable_control_reason(attribute, availability))
        }
        Err(reason) => {
            ControlButtonAttempt::Unavailable(format!("{attribute} could not be read: {reason}"))
        }
    }
}

fn unavailable_control_reason(attribute: &str, availability: ControlAvailability) -> String {
    if availability.available {
        format!("{attribute} is disabled")
    } else {
        format!("window exposes no pressable {attribute}")
    }
}

/// Bound every Accessibility call a control makes on a window element.
///
/// Elements are created per call, so this ceiling does not leak into later
/// readers. It keeps a control write or confirmation from inheriting the
/// ordinary 500 ms read timeout.
fn bound_control_messaging_timeout(element: &AXUIElement) {
    unsafe {
        let _ = element.set_messaging_timeout(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS);
    }
}

/// Issue the minimize request.
///
/// This does not wait for the Dock animation or read the fact back: the engine
/// confirms on a later generation and presses the button only if the fact
/// never arrives. Waiting here is what froze the pointer path for 200 ms and
/// then misread the in-flight animation as a failure.
pub(crate) fn write_minimize(window: &AXUIElement) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    set_boolean(window, "AXMinimized", true)
}

/// Issue the native full-screen request.
///
/// Like [`write_minimize`], success only means the write was accepted; the
/// system transition and its fact are confirmed by the caller on a later
/// engine-loop generation.
pub(crate) fn write_fullscreen(window: &AXUIElement) -> Result<(), WindowWriteError> {
    bound_control_messaging_timeout(window);
    match is_attribute_settable(window, "AXFullScreen") {
        Ok(true) => set_boolean(window, "AXFullScreen", true),
        Ok(false) => Err(WindowWriteError::Platform(
            "AXFullScreen is not settable".into(),
        )),
        Err(error) => Err(map_read_error(error)),
    }
}

/// Press a control's title-bar button and flatten the attempt into the
/// `Result` the writer port reports, so the engine can diagnose which stage
/// failed.
pub(crate) fn press_control_result(
    window: &AXUIElement,
    attribute: &str,
) -> Result<(), WindowWriteError> {
    control_attempt_result(press_window_control(window, attribute))
}

/// Pure half of [`press_control_result`].
fn control_attempt_result(attempt: ControlButtonAttempt) -> Result<(), WindowWriteError> {
    match attempt {
        ControlButtonAttempt::Pressed => Ok(()),
        ControlButtonAttempt::Unavailable(reason) => Err(WindowWriteError::Platform(reason)),
        ControlButtonAttempt::Refused(error) => Err(error),
    }
}

/// The window's current minimized / full-screen facts for confirming a
/// dispatched control action.
///
/// The element is located fresh: entering full screen changes its identity,
/// and the write that started the action is what invalidated the snapshot, so
/// a retained fact would be the wrong source.
pub(crate) fn control_state(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<Option<WindowControlState>, ReadError> {
    let Some(window) = locate_window(pid, window_id)? else {
        return Ok(None);
    };
    bound_control_messaging_timeout(&window);
    Ok(Some(WindowControlState {
        is_minimized: boolean_attribute(&window, "AXMinimized")?.unwrap_or(false),
        is_full_screen: boolean_attribute(&window, "AXFullScreen")?.unwrap_or(false),
    }))
}

fn map_read_error(error: ReadError) -> WindowWriteError {
    match error {
        ReadError::AccessibilityDenied => WindowWriteError::AccessibilityDenied,
        other => WindowWriteError::Platform(other.to_string()),
    }
}

pub(crate) fn perform_action(element: &AXUIElement, action: &str) -> Result<(), WindowWriteError> {
    let error = unsafe { element.perform_action(&CFString::from_str(action)) };
    write_result(error, action)
}

fn set_attribute(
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

pub(crate) fn is_standard_window(facts: &AXWindowFacts) -> Option<bool> {
    facts
        .subrole
        .as_deref()
        .map(|subrole| subrole == "AXStandardWindow")
}

pub(crate) fn live_window(
    window: Window,
    facts: Option<&AXWindowFacts>,
    hidden: bool,
) -> LiveWindow {
    LiveWindow {
        window,
        frame: facts.and_then(|facts| facts.frame),
        title: facts.and_then(|facts| facts.title.clone()),
        subrole: facts.and_then(|facts| facts.subrole.clone()),
        identifier: facts.and_then(|facts| facts.identifier.clone()),
        has_titlebar: facts.is_some_and(|facts| facts.has_titlebar),
        is_movable: facts.is_some_and(|facts| facts.is_movable),
        is_resizable: facts.is_some_and(|facts| facts.is_resizable),
        is_minimized: facts.is_some_and(|facts| facts.is_minimized),
        is_full_screen: facts.is_some_and(|facts| facts.is_full_screen),
        is_hidden: hidden,
    }
}

/// The system's focused window read directly, without a full snapshot
/// generation.
///
/// `ApplicationActivated` names the new frontmost application immediately, but
/// the window inventory that carries `focused` is captured on a background
/// thread and can lag by over a second. This reads only the two cheap
/// questions that name the window — AppKit's frontmost application and that
/// application's `AXFocusedWindow` — and deliberately skips the remaining
/// facts: every caller of the event-time fact needs only the window identity.
pub(crate) fn focused_live_window() -> Result<Option<LiveWindow>, ReadError> {
    let Some((window_id, pid, _element)) = focused_window()? else {
        return Ok(None);
    };
    Ok(Some(live_window(
        Window {
            id: window_id,
            pid,
            app_name: None,
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        None,
        crate::appkit::app_is_hidden(pid.0),
    )))
}

pub(crate) fn apply_attribute_limits(limits: &mut WindowLimits, facts: &AXWindowFacts) {
    *limits = limits.conservative_merge(WindowLimits {
        min_width: facts.min_width,
        min_height: facts.min_height,
        max_width: facts.max_width,
        max_height: facts.max_height,
        min_width_known: facts.min_width_known,
        min_height_known: facts.min_height_known,
        max_width_known: facts.max_width_known,
        max_height_known: facts.max_height_known,
    });
}

fn is_attribute_settable(element: &AXUIElement, name: &str) -> Result<bool, ReadError> {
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

fn boolean_attribute(element: &AXUIElement, name: &str) -> Result<Option<bool>, ReadError> {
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
fn size_attribute_outcome(element: &AXUIElement, name: &str) -> AttributeRead<spool_domain::Size> {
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
        AttributeRead::Read(Some(spool_domain::Size::new(size.width, size.height)))
    } else {
        AttributeRead::Failed(ReadError::Platform(format!(
            "AX attribute {name} could not decode a size"
        )))
    }
}

fn string_attribute(element: &AXUIElement, name: &str) -> Result<Option<String>, ReadError> {
    let Some(value) = copy_attribute(element, name)? else {
        return Ok(None);
    };
    value
        .downcast::<CFString>()
        .map(|value| Some(value.to_string()))
        .map_err(|_| ReadError::Platform(format!("AX attribute {name} was not a string")))
}

fn size_attribute(
    element: &AXUIElement,
    name: &str,
) -> Result<Option<spool_domain::Size>, ReadError> {
    // The frame reads `AXSize`, which is supported everywhere; mapping an
    // unsupported answer to `None` keeps its historical shape.
    apply_attribute_read(size_attribute_outcome(element, name))
}

fn frame(element: &AXUIElement) -> Option<Rect> {
    let position = point_attribute(element, "AXPosition").ok().flatten()?;
    let size = size_attribute(element, "AXSize").ok().flatten()?;
    Some(Rect::new(position.x, position.y, size.width, size.height))
}

fn point_attribute(element: &AXUIElement, name: &str) -> Result<Option<NSPoint>, ReadError> {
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

fn ax_error(error: AXError, operation: &str) -> ReadError {
    if error == AXError::APIDisabled {
        ReadError::AccessibilityDenied
    } else if error == AXError::CannotComplete {
        ReadError::Timeout(operation.into())
    } else {
        ReadError::Platform(format!("{operation} failed with AXError({})", error.0))
    }
}

#[cfg(test)]
mod tests {
    use super::enhanced_ui_write_lock;
    use super::{
        AXWindowFacts, CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, ControlAvailability,
        ControlButtonAttempt, FocusSource, MESSAGING_TIMEOUT_SECONDS,
        REMOTE_ELEMENT_ID_CACHE_LIMIT, REMOTE_ELEMENT_ID_LIMIT, REMOTE_SCAN_BUDGET,
        StandInControlCapabilities, apply_attribute_limits, ax_error, control_attempt_result,
        first_matching_candidate, focus_sources, remote_token, resolve_button_attempt,
        resolve_control_capabilities,
    };
    use objc2_application_services::AXError;
    use spool_domain::{ProcessId, ReadError, WindowId, WindowLimits, WindowWriteError};
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    /// The private entry point reads a fixed 20-byte token: pid at 0, an unused
    /// word at 4, the `coco` marker at 8, and the element id at 0x0c. yabai and
    /// AltTab build the same layout; a mistake here silently scans nothing.
    #[test]
    fn the_remote_token_carries_pid_marker_and_element_id() {
        let element_id = 0x1234_5678_9abc_u64;
        let token = remote_token(ProcessId(72_075), element_id).expect("token allocates");
        let bytes = token.to_vec();
        assert_eq!(bytes.len(), 0x14);
        assert_eq!(i32::from_ne_bytes(bytes[0..4].try_into().unwrap()), 72_075);
        assert_eq!(&bytes[4..8], &[0, 0, 0, 0]);
        assert_eq!(
            u32::from_ne_bytes(bytes[8..12].try_into().unwrap()),
            0x636f_636f
        );
        assert_eq!(
            u64::from_ne_bytes(bytes[0x0c..0x14].try_into().unwrap()),
            element_id
        );
    }

    /// The off-Space scan must stay bounded: a miss is the expensive case and
    /// the quit path cannot afford an unbounded probe.
    #[test]
    fn the_off_space_scan_is_bounded() {
        assert_eq!(REMOTE_SCAN_BUDGET, Duration::from_millis(250));
        assert_eq!(REMOTE_ELEMENT_ID_LIMIT, 0x7ffe);
        assert_eq!(REMOTE_ELEMENT_ID_CACHE_LIMIT, 256);
    }

    /// `-25204` (`kAXErrorCannotComplete`) from the system-wide element must
    /// not be the only way to name the focused window: AppKit's frontmost
    /// application is tried first, and the system-wide query stays as the
    /// fallback.
    #[test]
    fn the_frontmost_application_is_read_before_the_system_wide_element() {
        assert_eq!(
            focus_sources(Some(ProcessId(1019)), ProcessId(999)),
            vec![
                FocusSource::FrontmostApplication(ProcessId(1019)),
                FocusSource::SystemWideApplication,
            ]
        );
        assert_eq!(
            focus_sources(None, ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "without an AppKit frontmost application only the documented query remains"
        );
        assert_eq!(
            focus_sources(Some(ProcessId(999)), ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "Spool's own auxiliary windows must never name the focused window"
        );
        assert_eq!(
            focus_sources(Some(ProcessId(0)), ProcessId(999)),
            vec![FocusSource::SystemWideApplication],
            "a dead pid is not a usable source"
        );
    }

    #[test]
    fn capabilities_prefer_buttons_and_fall_back_to_settable_window_attributes() {
        let available = ControlAvailability::available();
        let disabled = ControlAvailability::disabled();
        let missing = ControlAvailability::missing();

        // Buttons win even when the window attribute is settable.
        assert_eq!(
            resolve_control_capabilities(available, disabled, disabled, true, true, false),
            StandInControlCapabilities {
                close: available,
                minimize: disabled,
                fullscreen: disabled,
                is_full_screen: false,
            }
        );

        // No button element: a settable AXMinimized / AXFullScreen still makes
        // the action available.
        assert_eq!(
            resolve_control_capabilities(available, missing, missing, true, true, true),
            StandInControlCapabilities {
                close: available,
                minimize: available,
                fullscreen: available,
                is_full_screen: true,
            }
        );

        // Nothing settable and no element: the control is missing (hidden),
        // not disabled.
        assert_eq!(
            resolve_control_capabilities(available, missing, missing, false, false, false),
            StandInControlCapabilities {
                close: available,
                minimize: missing,
                fullscreen: missing,
                is_full_screen: false,
            }
        );
    }

    #[test]
    fn messaging_timeout_is_fixed_at_500ms_and_cannot_complete_maps_to_timeout() {
        assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
        assert_eq!(
            ax_error(AXError::CannotComplete, "AXWindows"),
            ReadError::Timeout("AXWindows".into())
        );
        assert_eq!(
            ax_error(AXError::APIDisabled, "AXWindows"),
            ReadError::AccessibilityDenied
        );
        assert_eq!(
            ax_error(AXError::Failure, "AXWindows"),
            ReadError::Platform(format!(
                "AXWindows failed with AXError({})",
                AXError::Failure.0
            ))
        );
    }

    /// The button attempt flattens into the writer port's `Result` without
    /// losing which side failed: a press succeeds, an unusable button carries
    /// its reason, a refused press keeps its own variant.
    #[test]
    fn a_control_press_attempt_maps_to_the_writer_result() {
        assert_eq!(
            control_attempt_result(ControlButtonAttempt::Pressed),
            Ok(())
        );
        assert_eq!(
            control_attempt_result(ControlButtonAttempt::Unavailable(
                "AXMinimizeButton is disabled".into()
            )),
            Err(WindowWriteError::Platform(
                "AXMinimizeButton is disabled".into()
            ))
        );
        assert_eq!(
            control_attempt_result(ControlButtonAttempt::Refused(WindowWriteError::Platform(
                "AXPress timed out".into()
            ))),
            Err(WindowWriteError::Platform("AXPress timed out".into()))
        );
        assert_eq!(
            control_attempt_result(ControlButtonAttempt::Refused(
                WindowWriteError::AccessibilityDenied
            )),
            Err(WindowWriteError::AccessibilityDenied)
        );
    }

    /// The control ceiling is 75 ms while ordinary reads keep 500 ms.
    #[test]
    fn the_button_timeout_is_short_and_reads_keep_500ms() {
        assert_eq!(CONTROL_BUTTON_MESSAGING_TIMEOUT_SECONDS, 0.075);
        assert_eq!(MESSAGING_TIMEOUT_SECONDS, 0.5);
    }

    /// A disabled or absent button is never pressed; the reason names why.
    #[test]
    fn an_unusable_button_is_never_pressed() {
        for availability in [
            ControlAvailability::disabled(),
            ControlAvailability::missing(),
        ] {
            let expected = if availability.available {
                "AXMinimizeButton is disabled"
            } else {
                "window exposes no pressable AXMinimizeButton"
            };
            let presses = Cell::new(0);
            let attempt = resolve_button_attempt("AXMinimizeButton", Ok(availability), || {
                presses.set(presses.get() + 1);
                Ok(())
            });
            match &attempt {
                ControlButtonAttempt::Unavailable(reason) => assert_eq!(reason, expected),
                other => panic!("expected an unavailable button, got {other:?}"),
            }
            assert_eq!(presses.get(), 0, "an unusable button must not be pressed");
        }
    }

    /// An unreadable button probe is treated as unavailable, not fatal.
    #[test]
    fn an_unreadable_button_probe_is_unavailable() {
        let attempt = resolve_button_attempt(
            "AXMinimizeButton",
            Err("AX button actions timed out".into()),
            || panic!("an unreadable button must not be pressed"),
        );
        match &attempt {
            ControlButtonAttempt::Unavailable(reason) => assert_eq!(
                reason,
                "AXMinimizeButton could not be read: AX button actions timed out"
            ),
            other => panic!("expected an unavailable button, got {other:?}"),
        }
    }

    /// The single-window fallback only answers for the requested window, and
    /// only from the attributes it is given, in order.
    #[test]
    fn the_single_window_fallback_matches_only_the_requested_window() {
        let identity =
            |window_id: &WindowId| -> Result<Option<WindowId>, ReadError> { Ok(Some(*window_id)) };

        // The focused window is a different one; the main window is the target.
        assert_eq!(
            first_matching_candidate(
                [Ok(Some(WindowId(2))), Ok(Some(WindowId(1)))],
                identity,
                WindowId(1),
            ),
            Ok(Some(WindowId(1))),
            "a candidate that is not the requested window must not be accepted"
        );

        // Neither attribute names the target: no match, not a wrong element.
        assert_eq!(
            first_matching_candidate(
                [Ok(Some(WindowId(2))), Ok(Some(WindowId(3)))],
                identity,
                WindowId(1),
            ),
            Ok(None)
        );

        // No focused window at all still leaves the main window to try.
        assert_eq!(
            first_matching_candidate([Ok(None), Ok(Some(WindowId(1)))], identity, WindowId(1)),
            Ok(Some(WindowId(1)))
        );

        // An unreadable focused attribute must not hide a readable main window.
        assert_eq!(
            first_matching_candidate(
                [
                    Err(ReadError::Timeout("AXFocusedWindow".into())),
                    Ok(Some(WindowId(1))),
                ],
                identity,
                WindowId(1),
            ),
            Ok(Some(WindowId(1)))
        );
    }

    /// The `AXWindows` lookup now routes through the same policy: a sibling
    /// window whose identifier read answers `cannotComplete` is skipped, so a
    /// readable target listed after it is still found. Losing that would put
    /// back the `AX window identifier timed out` failure that made a healthy
    /// helper window impossible to raise.
    #[test]
    fn an_unreadable_sibling_does_not_hide_the_requested_ax_window() {
        let identity =
            |window_id: &WindowId| -> Result<Option<WindowId>, ReadError> { Ok(Some(*window_id)) };
        let unreadable = || -> Result<Option<WindowId>, ReadError> {
            Err(ReadError::Timeout("AX window identifier".into()))
        };
        assert_eq!(
            first_matching_candidate(
                [Ok(Some(WindowId(2))), unreadable(), Ok(Some(WindowId(1))),],
                identity,
                WindowId(1),
            ),
            Ok(Some(WindowId(1))),
            "a busy sibling must not end the lookup before the target is seen"
        );
        // With nothing matched the failure is still reported, not `Ok(None)`.
        assert_eq!(
            first_matching_candidate([Ok(Some(WindowId(2))), unreadable()], identity, WindowId(1),),
            Err(ReadError::Timeout("AX window identifier".into()))
        );
    }

    /// A failed read is not proof the window is absent: with no candidate left
    /// to match, the read error is the answer ADR-0032 wants.
    #[test]
    fn the_single_window_fallback_surfaces_a_read_failure_when_nothing_matches() {
        assert_eq!(
            first_matching_candidate(
                [
                    Err(ReadError::Timeout("AXFocusedWindow".into())),
                    Ok(Some(WindowId(2))),
                ],
                |window_id: &WindowId| Ok(Some(*window_id)),
                WindowId(1),
            ),
            Err(ReadError::Timeout("AXFocusedWindow".into()))
        );
        assert_eq!(
            first_matching_candidate(
                [Ok::<_, ReadError>(None), Ok(None)],
                |window_id: &WindowId| Ok(Some(*window_id)),
                WindowId(1),
            ),
            Ok(None)
        );
    }

    // -----------------------------------------------------------------------
    // Size-limit attribute availability
    // -----------------------------------------------------------------------

    use super::{
        AttributeAvailability, AttributeAvailabilityCache, AttributeRead,
        combine_window_limits_availability,
    };

    /// `AXMinSize` / `AXMaxSize` answer -25205 on every macOS 27 window, so the
    /// process must pay for that discovery once, not once per window per
    /// snapshot generation.
    #[test]
    fn an_unsupported_size_attribute_is_probed_once_per_process() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let mut read = || -> AttributeRead<f64> {
            probes.set(probes.get() + 1);
            AttributeRead::Unsupported
        };

        for _ in 0..8 {
            assert_eq!(cache.read(&mut read), Ok(None));
        }

        assert_eq!(
            probes.get(),
            1,
            "only the first read may reach Accessibility"
        );
        assert_eq!(cache.state(), AttributeAvailability::Unsupported);
    }

    /// -25212 (`kAXErrorNoValue`) means the attribute exists and has no value
    /// on this window. It must not disable later windows: `AXIdentifier` is
    /// exactly this case, where some applications answer and some do not.
    #[test]
    fn a_no_value_answer_keeps_the_attribute_available_for_later_windows() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let values = [None, Some("TerminalWindowRestoration")];
        let mut read = || {
            let value = values[probes.get().min(values.len() - 1)];
            probes.set(probes.get() + 1);
            AttributeRead::Read(value.map(str::to_string))
        };

        assert_eq!(cache.read(&mut read), Ok(None));
        assert_eq!(
            cache.read(&mut read),
            Ok(Some("TerminalWindowRestoration".into()))
        );

        assert_eq!(
            probes.get(),
            2,
            "a no-value answer is not a missing attribute"
        );
        assert_eq!(cache.state(), AttributeAvailability::Available);
    }

    /// A timeout or a denied read says nothing about support; the next read
    /// must probe again instead of silently returning `None` forever.
    #[test]
    fn an_unreadable_probe_leaves_the_attribute_unknown() {
        let cache = AttributeAvailabilityCache::new();
        let probes = Cell::new(0);
        let mut read = || {
            probes.set(probes.get() + 1);
            if probes.get() == 1 {
                AttributeRead::Failed(ReadError::Timeout("AXMinSize".into()))
            } else {
                AttributeRead::Read(Some(320.0))
            }
        };

        assert_eq!(
            cache.read(&mut read),
            Err(ReadError::Timeout("AXMinSize".into()))
        );
        assert_eq!(cache.state(), AttributeAvailability::Unknown);
        assert_eq!(cache.read(&mut read), Ok(Some(320.0)));
        assert_eq!(probes.get(), 2, "the retry must reach Accessibility");
    }

    /// Facts read from a window that cannot answer keep `WindowLimits` fully
    /// unknown; no panic and no invented bound. SkyLight-supplied limits keep
    /// their values through the conservative merge.
    #[test]
    fn unreadable_size_facts_leave_limits_unknown_without_panicking() {
        let facts = AXWindowFacts::default();
        let mut limits = WindowLimits::unknown();
        apply_attribute_limits(&mut limits, &facts);
        assert_eq!(limits, WindowLimits::unknown());
        assert!(limits.any_unknown());

        let skylight = WindowLimits::from_sizes(
            Some(spool_domain::Size::new(320.0, 200.0)),
            Some(spool_domain::Size::new(5_000.0, 4_000.0)),
        );
        let mut merged = skylight;
        apply_attribute_limits(&mut merged, &facts);
        assert_eq!(
            merged, skylight,
            "an absent AX attribute must not erase the WindowServer bound"
        );
    }

    /// Both attributes have to conclude unsupported before the source is
    /// SkyLight-only; one supported attribute still makes Accessibility a
    /// source, and one pending probe leaves the answer unknown.
    #[test]
    fn window_limits_availability_needs_both_attributes_to_conclude() {
        use AttributeAvailability::{Available, Unknown, Unsupported};
        use spool_domain::WindowLimitsAvailability::{Accessibility, WindowServerOnly};

        assert_eq!(
            combine_window_limits_availability(Unsupported, Unsupported),
            WindowServerOnly
        );
        assert_eq!(
            combine_window_limits_availability(Unsupported, Available),
            Accessibility
        );
        assert_eq!(
            combine_window_limits_availability(Available, Available),
            Accessibility
        );
        assert_eq!(
            combine_window_limits_availability(Unsupported, Unknown),
            spool_domain::WindowLimitsAvailability::Unknown
        );
        assert_eq!(
            combine_window_limits_availability(Unknown, Unknown),
            spool_domain::WindowLimitsAvailability::Unknown
        );
    }

    /// `AXEnhancedUserInterface` is a property of one application element, so
    /// two applications must not share a write lock. The registry hands the
    /// same lock back for the same pid, which is what keeps one application's
    /// frame protocol serial.
    #[test]
    fn enhanced_ui_write_locks_are_per_application() {
        let first = enhanced_ui_write_lock(ProcessId(48_001));
        let same = enhanced_ui_write_lock(ProcessId(48_001));
        let other = enhanced_ui_write_lock(ProcessId(48_002));
        assert!(
            Arc::ptr_eq(&first, &same),
            "one application keeps one write lock"
        );
        assert!(
            !Arc::ptr_eq(&first, &other),
            "different applications write under different locks"
        );
    }

    /// The guard is RAII: dropping it (including on an early return) releases
    /// the application's lock, so a settled restore cannot block the next one.
    #[test]
    fn dropping_the_write_guard_releases_the_application_lock() {
        let lock = enhanced_ui_write_lock(ProcessId(48_003));
        let guard = lock.lock().unwrap();
        let acquired = Arc::new(AtomicBool::new(false));
        let (attempting, observed) = mpsc::channel();
        let waiter = {
            let lock = Arc::clone(&lock);
            let acquired = Arc::clone(&acquired);
            std::thread::spawn(move || {
                attempting.send(()).unwrap();
                let _guard = lock.lock().unwrap();
                acquired.store(true, Ordering::SeqCst);
            })
        };
        observed.recv().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !acquired.load(Ordering::SeqCst),
            "the same application stays serialized while the guard is held"
        );
        drop(guard);
        waiter.join().unwrap();
        assert!(
            acquired.load(Ordering::SeqCst),
            "dropping the guard releases the application's lock"
        );
    }

    /// A panic inside a frame protocol must not leak the application's lock.
    /// The mutex becomes poisoned, and the same recovery the writer uses
    /// (`into_inner`) still acquires it, so later restores of that application
    /// are not deadlocked behind a panicking worker.
    #[test]
    fn a_panicking_protocol_releases_the_application_lock() {
        let lock = enhanced_ui_write_lock(ProcessId(48_004));
        let panicking = Arc::clone(&lock);
        let outcome = std::thread::spawn(move || {
            let _guard = panicking.lock().unwrap();
            panic!("synthetic panic while holding the write lock");
        })
        .join();
        assert!(outcome.is_err(), "the worker panicked as scripted");
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}
