use libloading::Library;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFloatingWindowLevel, NSScreen, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CFType, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDate, NSRect, NSRunLoop, NSSize};
use slat_platform_api::legacy::Rect;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

const SKYLIGHT_PATH: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";

/// An off-window rect used to express "no interactive handles".
///
/// The WindowServer never hits a window with it, so an empty interactive set
/// really passes every click through. A zero-area rect is deliberately not
/// relied on: whether a degenerate rect is empty depends on the private region
/// implementation. Research verified `CGSNewRegionWithRect`; the empty-region
/// constructor was only seen to exist, so its unknown ABI is not called.
const OFF_WINDOW_REGION_RECT: Rect = Rect::new(-10.0, -10.0, 1.0, 1.0);

/// The self-check window is opaque on purpose. `windowNumber(at:)` skips fully
/// transparent windows, which would make an empty shape look like pass-through
/// even when the window still captured clicks.
const SELF_CHECK_SIDE: f64 = 8.0;
const SELF_CHECK_ATTEMPTS: usize = 20;
const SELF_CHECK_INTERVAL_SECONDS: f64 = 0.01;

type CgError = i32;
type RegionRef = *mut c_void;

/// Symbols loaded from SkyLight. Every entry is required: a partial capability
/// cannot install a shape safely, so the caller gets `Unsupported`.
#[derive(Clone, Copy)]
pub(crate) struct InputShapeApi {
    main_connection_id: unsafe extern "C" fn() -> i32,
    set_window_event_shape: unsafe extern "C" fn(i32, u32, RegionRef) -> CgError,
    new_region_with_rect: unsafe extern "C" fn(*const CGRect, *mut RegionRef) -> CgError,
    union_region_with_rect:
        unsafe extern "C" fn(RegionRef, *const CGRect, *mut RegionRef) -> CgError,
}

/// One-time capability result. `Err` carries the missing symbol or the failed
/// self-check so the daemon can log exactly why the overlay is absent.
static CAPABILITY: OnceLock<Result<(), String>> = OnceLock::new();

/// Apply `rects` (window-local, top-left) as the window's interactive shape.
/// An empty list makes the whole window click-through.
pub(crate) fn apply(window: &NSWindow, rects: &[Rect]) -> Result<(), String> {
    apply_to_window(window.windowNumber(), rects)
}

/// Install the shape on an existing WindowServer window number. The overlay
/// keeps its number in shared state so a mouse-up handler can shrink the shape
/// without borrowing the presenter.
pub(crate) fn apply_to_window(number: isize, rects: &[Rect]) -> Result<(), String> {
    let api = api()?;
    if number <= 0 {
        return Err("the window has no WindowServer number yet".into());
    }
    let region = build_region(api, rects)?;
    let connection = unsafe { (api.main_connection_id)() };
    let result = unsafe { (api.set_window_event_shape)(connection, number as u32, region) };
    release_region(region);
    if result == 0 {
        Ok(())
    } else {
        Err(format!("SLSSetWindowEventShape returned CGError {result}"))
    }
}

/// Probe the symbols and prove, with an opaque throwaway window, that an empty
/// shape really passes the WindowServer hit test through. The result is cached
/// for the whole process: the capability cannot change at runtime.
pub(crate) fn ensure_supported(marker: MainThreadMarker) -> Result<(), String> {
    CAPABILITY
        .get_or_init(|| {
            api().map_err(|error| format!("input shape symbols: {error}"))?;
            self_check(marker)
        })
        .clone()
}

/// Run the capability probe and record its one-time conclusion on the caller's
/// diagnostics sink (the daemon passes the `desktop` category). The per-Space
/// overlay presenter attaches this in ticket 02.
pub(crate) fn ensure_supported_with_diagnostics(
    marker: MainThreadMarker,
    diagnostics: &dyn slat_platform_api::legacy::DiagnosticsReporting,
) -> Result<(), String> {
    let result = ensure_supported(marker);
    static REPORTED: OnceLock<()> = OnceLock::new();
    if REPORTED.set(()).is_ok() {
        record_capability(&result, diagnostics);
    }
    result
}

/// The probe's conclusion as a plain `bool`, recording the one-time
/// conclusion when a diagnostics sink is attached. The composition root uses
/// this to fail the Slot Drag Handle closed when the private shape is not
/// available.
pub(crate) fn ensure_supported_with_diagnostics_or_none(
    marker: MainThreadMarker,
    diagnostics: Option<&dyn slat_platform_api::legacy::DiagnosticsReporting>,
) -> bool {
    match diagnostics {
        Some(diagnostics) => ensure_supported_with_diagnostics(marker, diagnostics).is_ok(),
        None => ensure_supported(marker).is_ok(),
    }
}

/// Record the capability conclusion exactly as the daemon's `desktop` category
/// receives it. Separated from the live probe so the payload is deterministic.
pub(super) fn record_capability(
    result: &Result<(), String>,
    diagnostics: &dyn slat_platform_api::legacy::DiagnosticsReporting,
) {
    let mut fields = std::collections::BTreeMap::new();
    match result {
        Ok(()) => {
            fields.insert("status".into(), "supported".into());
            fields.insert("selfCheck".into(), "pass".into());
            diagnostics.report(slat_platform_api::legacy::DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                "input shape capability",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
        Err(error) => {
            fields.insert("status".into(), "unsupported".into());
            fields.insert("selfCheck".into(), "fail".into());
            fields.insert("reason".into(), error.clone());
            diagnostics.report(slat_platform_api::legacy::DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Error,
                "input shape unavailable",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
    }
}

/// The pure rectangle helpers are exercised by unit tests; the real hit test
/// can only run in a live GUI session, so it is a probe/runtime self-check.
fn self_check(marker: MainThreadMarker) -> Result<(), String> {
    let screens = NSScreen::screens(marker);
    if screens.is_empty() {
        return Err("input shape self-check found no screen".into());
    }
    let visible = screens.objectAtIndex(0).visibleFrame();
    let origin = objc2_foundation::NSPoint::new(
        visible.origin.x + visible.size.width - SELF_CHECK_SIDE - 24.0,
        visible.origin.y + 12.0,
    );
    let frame = NSRect::new(origin, NSSize::new(SELF_CHECK_SIDE, SELF_CHECK_SIDE));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setOpaque(true);
    window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.0, 0.0, 0.0, 1.0,
    )));
    window.setIgnoresMouseEvents(false);
    window.setLevel(NSFloatingWindowLevel);
    window.orderFrontRegardless();
    window.displayIfNeeded();

    let point = objc2_foundation::NSPoint::new(
        origin.x + SELF_CHECK_SIDE / 2.0,
        origin.y + SELF_CHECK_SIDE / 2.0,
    );
    let hit = || NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(point, 0, marker);
    let number = window.windowNumber();
    if number <= 0 {
        window.orderOut(None);
        return Err("the self-check window never reached the WindowServer".into());
    }

    let mut observed = hit();
    for _ in 0..SELF_CHECK_ATTEMPTS {
        if observed == number {
            break;
        }
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(
            SELF_CHECK_INTERVAL_SECONDS,
        ));
        observed = hit();
    }
    if observed != number {
        window.orderOut(None);
        return Err(format!(
            "the self-check window was not the hit-test target (expected #{number}, got #{observed})"
        ));
    }

    let shape = apply(&window, &[]);
    if let Err(error) = shape {
        window.orderOut(None);
        return Err(format!("empty input shape could not be installed: {error}"));
    }
    let after_empty = hit();
    window.orderOut(None);
    if after_empty == number {
        return Err("an empty input shape still captured the hit test".into());
    }
    Ok(())
}

pub(super) fn api() -> Result<&'static InputShapeApi, String> {
    static API: OnceLock<Result<InputShapeApi, String>> = OnceLock::new();
    API.get_or_init(load_api)
        .as_ref()
        .map_err(|error| error.clone())
}

fn load_api() -> Result<InputShapeApi, String> {
    let library: &'static Library = Box::leak(Box::new(unsafe {
        Library::new(SKYLIGHT_PATH).map_err(|error| format!("dlopen SkyLight: {error}"))?
    }));
    let mut missing = Vec::new();
    macro_rules! symbol {
        ($name:literal, $type:ty) => {{
            match unsafe { library.get::<$type>(concat!($name, "\0").as_bytes()) } {
                Ok(symbol) => Some(*symbol),
                Err(_) => {
                    missing.push($name);
                    None
                }
            }
        }};
    }
    // `CGSSetWindowEventShape` is the same entry point under its older name.
    let set_window_event_shape = match unsafe {
        library.get::<unsafe extern "C" fn(i32, u32, RegionRef) -> CgError>(
            b"SLSSetWindowEventShape\0",
        )
    } {
        Ok(symbol) => Some(*symbol),
        Err(_) => match unsafe {
            library.get::<unsafe extern "C" fn(i32, u32, RegionRef) -> CgError>(
                b"CGSSetWindowEventShape\0",
            )
        } {
            Ok(symbol) => Some(*symbol),
            Err(_) => {
                missing.push("SLSSetWindowEventShape/CGSSetWindowEventShape");
                None
            }
        },
    };
    let main_connection_id = symbol!("SLSMainConnectionID", unsafe extern "C" fn() -> i32);
    let new_region_with_rect = symbol!(
        "CGSNewRegionWithRect",
        unsafe extern "C" fn(*const CGRect, *mut RegionRef) -> CgError
    );
    let union_region_with_rect = symbol!(
        "CGSUnionRegionWithRect",
        unsafe extern "C" fn(RegionRef, *const CGRect, *mut RegionRef) -> CgError
    );
    if !missing.is_empty() {
        return Err(format!("missing {}", missing.join(", ")));
    }
    Ok(InputShapeApi {
        main_connection_id: main_connection_id.expect("checked above"),
        set_window_event_shape: set_window_event_shape.expect("checked above"),
        new_region_with_rect: new_region_with_rect.expect("checked above"),
        union_region_with_rect: union_region_with_rect.expect("checked above"),
    })
}

fn build_region(api: &InputShapeApi, rects: &[Rect]) -> Result<RegionRef, String> {
    let rects: &[Rect] = if rects.is_empty() {
        std::slice::from_ref(&OFF_WINDOW_REGION_RECT)
    } else {
        rects
    };
    let mut region: RegionRef = std::ptr::null_mut();
    for (index, rect) in rects.iter().enumerate() {
        let cg_rect = cg_rect(*rect);
        if index == 0 {
            let error = unsafe { (api.new_region_with_rect)(&cg_rect, &mut region) };
            if error != 0 || region.is_null() {
                return Err(format!("CGSNewRegionWithRect returned CGError {error}"));
            }
        } else {
            let mut union: RegionRef = std::ptr::null_mut();
            let error = unsafe { (api.union_region_with_rect)(region, &cg_rect, &mut union) };
            release_region(region);
            if error != 0 || union.is_null() {
                release_region(union);
                return Err(format!("CGSUnionRegionWithRect returned CGError {error}"));
            }
            region = union;
        }
    }
    Ok(region)
}

fn cg_rect(rect: Rect) -> CGRect {
    CGRect::new(
        CGPoint::new(rect.origin.x, rect.origin.y),
        CGSize::new(rect.size.width, rect.size.height),
    )
}

/// The WindowServer copies the region inside `SLSSetWindowEventShape`, so the
/// caller releases it immediately (research §3.3, verified on macOS 27).
fn release_region(region: RegionRef) {
    let Some(region) = NonNull::new(region) else {
        return;
    };
    unsafe {
        drop(CFRetained::<CFType>::from_raw(region.cast::<CFType>()));
    }
}
