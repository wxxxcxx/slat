//! Private WindowServer input shape for the BelowNormal Underlay panel.
//!
//! One panel per Space receives clicks only on its interactive handles; every
//! other pixel, and every handle pixel a normal window covers, has to reach the
//! application below. AppKit has no public per-region mouse shape, so this
//! module wraps the private `SLSSetWindowEventShape` plus the CoreGraphics
//! region constructors. The capability is probed once, verified with a real hit
//! test, and fails closed: an unavailable or misbehaving symbol never produces
//! a window that could eat a click.
//!
//! [`ShapeModel`] holds the freeze rules as plain data;
//! `super::interaction_input::ShapeState` is the only part that touches a
//! window number.

use libloading::Library;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFloatingWindowLevel, NSScreen, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CFType, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDate, NSRect, NSRunLoop, NSSize};
use spool_domain::Rect;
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

/// Translate an engine-space rectangle into overlay window-local coordinates.
///
/// Engine rectangles are global with a top-left origin; the window-local shape
/// uses the same convention, so this is only the display origin translation.
/// No `y` flip happens here.
pub(crate) fn window_local_rect(rect: Rect, display_frame: Rect) -> Rect {
    Rect::new(
        rect.origin.x - display_frame.origin.x,
        rect.origin.y - display_frame.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

/// The interactive handle rectangles as one window-local static union.
///
/// Every boundary is preserved exactly (no inflation); identical rectangles are
/// collapsed so the region union does not repeat work. Overlapping rectangles
/// stay overlapping: the private region API performs the union.
pub(crate) fn window_local_rects(rects: &[Rect], display_frame: Rect) -> Vec<Rect> {
    let mut local = Vec::with_capacity(rects.len());
    for rect in rects {
        let rect = window_local_rect(*rect, display_frame);
        if !local.contains(&rect) {
            local.push(rect);
        }
    }
    local
}

/// The pure state behind one window's installed shape.
///
/// A mouse down freezes the shape until the matching mouse up, so a drag that
/// leaves the handle keeps working. The freeze lives here, away from AppKit, so
/// the freeze/recompute rules are testable without a WindowServer: the AppKit
/// wrapper only installs whatever [`ShapeModel::desired`] reports.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapeModel {
    window_frame: Rect,
    handles: Vec<Rect>,
    /// The engine-space handle set captured at mouse down. While a gesture owns
    /// the shape, the union stays this set even if placements change; the
    /// panel may still move, so the frozen set is re-expressed against the
    /// current window frame.
    frozen_handles: Option<Vec<Rect>>,
    applied: Vec<Rect>,
}

impl ShapeModel {
    pub(crate) fn new(window_frame: Rect) -> Self {
        Self {
            window_frame,
            handles: Vec::new(),
            frozen_handles: None,
            applied: Vec::new(),
        }
    }

    /// Move the origin the shape is expressed against. Called when the panel
    /// is resized or moved: the pinned screen rectangles (the frozen ones
    /// during a gesture, the current placements otherwise) are re-expressed
    /// against the new origin, so a visible handle never slides with the panel.
    pub(crate) fn set_window_frame(&mut self, window_frame: Rect) {
        self.window_frame = window_frame;
    }

    pub(crate) fn set_handles(&mut self, handles: Vec<Rect>) {
        self.handles = handles;
    }

    pub(crate) fn begin_drag(&mut self) {
        if self.frozen_handles.is_none() {
            self.frozen_handles = Some(self.handles.clone());
        }
    }

    #[cfg(test)]
    pub(crate) fn is_frozen(&self) -> bool {
        self.frozen_handles.is_some()
    }

    /// Finish a frozen gesture. Returns whether a freeze was actually active,
    /// which is the only case that needs a fresh install.
    pub(crate) fn end_drag(&mut self) -> bool {
        self.frozen_handles.take().is_some()
    }

    /// The window-local shape to install right now. A frozen gesture keeps the
    /// handle set captured at mouse down; an empty vector means the whole
    /// window passes clicks through.
    pub(crate) fn desired(&self) -> Vec<Rect> {
        let handles = self.frozen_handles.as_ref().unwrap_or(&self.handles);
        window_local_rects(handles, self.window_frame)
    }

    /// The engine-space handles the shape is frozen to, if a gesture owns it.
    #[cfg(test)]
    pub(crate) fn frozen_handles(&self) -> Option<&[Rect]> {
        self.frozen_handles.as_deref()
    }

    /// Remember what is actually installed. macOS owns hide/show across Spaces
    /// and may drop the private region, so callers reinstall even when the
    /// logical set is unchanged.
    pub(crate) fn note_applied(&mut self, rects: Vec<Rect>) {
        self.applied = rects;
    }

    pub(crate) fn applied(&self) -> &[Rect] {
        &self.applied
    }

    #[cfg(test)]
    pub(crate) fn handles(&self) -> &[Rect] {
        &self.handles
    }
}

/// Convert a window-local top-left rectangle into an AppKit layer rect.
///
/// `CALayer` frames use a bottom-left origin inside the window, so only the
/// vertical axis changes. Values stay in points; backing scale is AppKit's job.
pub(crate) fn appkit_layer_rect(local: Rect, window_height: f64) -> Rect {
    Rect::new(
        local.origin.x,
        window_height - local.origin.y - local.size.height,
        local.size.width,
        local.size.height,
    )
}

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
    diagnostics: &dyn spool_domain::DiagnosticsReporting,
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
    diagnostics: Option<&dyn spool_domain::DiagnosticsReporting>,
) -> bool {
    match diagnostics {
        Some(diagnostics) => ensure_supported_with_diagnostics(marker, diagnostics).is_ok(),
        None => ensure_supported(marker).is_ok(),
    }
}

/// Record the capability conclusion exactly as the daemon's `desktop` category
/// receives it. Separated from the live probe so the payload is deterministic.
fn record_capability(
    result: &Result<(), String>,
    diagnostics: &dyn spool_domain::DiagnosticsReporting,
) {
    let mut fields = std::collections::BTreeMap::new();
    match result {
        Ok(()) => {
            fields.insert("status".into(), "supported".into());
            fields.insert("selfCheck".into(), "pass".into());
            diagnostics.report(spool_domain::DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "input shape capability",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
        Err(error) => {
            fields.insert("status".into(), "unsupported".into());
            fields.insert("selfCheck".into(), "fail".into());
            fields.insert("reason".into(), error.clone());
            diagnostics.report(spool_domain::DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Error,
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

fn api() -> Result<&'static InputShapeApi, String> {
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

#[cfg(test)]
mod tests {
    use super::{
        ShapeModel, appkit_layer_rect, record_capability, window_local_rect, window_local_rects,
    };
    use spool_domain::{DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, Rect};

    #[test]
    fn no_handles_produce_an_empty_shape_that_passes_every_click_through() {
        let model = ShapeModel::new(Rect::new(10.0, 20.0, 800.0, 600.0));
        assert_eq!(model.desired(), Vec::<Rect>::new());
        assert_eq!(
            window_local_rects(&[], Rect::new(10.0, 20.0, 800.0, 600.0)),
            []
        );
    }

    #[test]
    fn a_drag_freezes_the_shape_and_mouse_up_uses_the_latest_placements() {
        let frame = Rect::new(100.0, 50.0, 800.0, 600.0);
        let slot = Rect::new(200.0, 150.0, 24.0, 18.0);
        let split = Rect::new(400.0, 300.0, 8.0, 64.0);
        let mut model = ShapeModel::new(frame);
        model.set_handles(vec![slot]);
        assert_eq!(model.desired(), vec![Rect::new(100.0, 100.0, 24.0, 18.0)]);

        model.begin_drag();
        assert!(model.is_frozen());
        model.set_handles(vec![slot, split]);
        assert_eq!(
            model.desired(),
            vec![Rect::new(100.0, 100.0, 24.0, 18.0)],
            "a frozen gesture keeps the mouse-down union even when placements change"
        );

        assert!(model.end_drag());
        assert_eq!(
            model.desired(),
            vec![
                Rect::new(100.0, 100.0, 24.0, 18.0),
                Rect::new(300.0, 250.0, 8.0, 64.0),
            ],
            "mouse up recomputes from the placements that arrived during the drag"
        );
        assert!(!model.end_drag(), "a second mouse up is not another freeze");
    }

    #[test]
    fn moving_the_window_re_expresses_the_same_handles_locally() {
        let mut model = ShapeModel::new(Rect::new(100.0, 50.0, 800.0, 600.0));
        model.set_handles(vec![Rect::new(200.0, 150.0, 8.0, 64.0)]);
        assert_eq!(model.desired(), vec![Rect::new(100.0, 100.0, 8.0, 64.0)]);
        model.set_window_frame(Rect::new(150.0, 25.0, 800.0, 600.0));
        assert_eq!(
            model.desired(),
            vec![Rect::new(50.0, 125.0, 8.0, 64.0)],
            "the installed region is relative to the panel, not the display"
        );
    }

    #[test]
    fn a_frozen_gesture_follows_the_panel_and_still_ends_on_the_latest_placements() {
        let mut model = ShapeModel::new(Rect::new(100.0, 50.0, 800.0, 600.0));
        let handle = Rect::new(200.0, 150.0, 24.0, 18.0);
        model.set_handles(vec![handle]);
        model.begin_drag();
        // The panel may move or grow while a gesture is in flight (a band
        // appears, a handle disappears). The frozen screen rectangle must not
        // move with it, so it is re-expressed against the new origin.
        model.set_window_frame(Rect::new(150.0, 25.0, 900.0, 700.0));
        assert_eq!(
            model.desired(),
            vec![Rect::new(50.0, 125.0, 24.0, 18.0)],
            "the frozen handle keeps its screen position"
        );
        assert_eq!(model.frozen_handles(), Some(&[handle][..]));
        assert!(model.end_drag());
        assert!(model.frozen_handles().is_none());
    }

    #[test]
    fn the_applied_set_is_only_what_the_model_was_told_was_installed() {
        let mut model = ShapeModel::new(Rect::new(0.0, 0.0, 10.0, 10.0));
        model.set_handles(vec![Rect::new(1.0, 2.0, 3.0, 4.0)]);
        assert!(model.applied().is_empty());
        model.note_applied(vec![Rect::new(1.0, 2.0, 3.0, 4.0)]);
        assert_eq!(model.applied(), [Rect::new(1.0, 2.0, 3.0, 4.0)]);
        assert_eq!(model.handles(), [Rect::new(1.0, 2.0, 3.0, 4.0)]);
    }

    #[test]
    fn window_local_rect_only_translates_the_display_origin() {
        let display = Rect::new(1000.0, 800.0, 1470.0, 956.0);
        assert_eq!(
            window_local_rect(Rect::new(1100.0, 820.0, 24.0, 18.0), display),
            Rect::new(100.0, 20.0, 24.0, 18.0)
        );

        // A secondary display to the left of the primary has a negative origin;
        // the menu bar offset lives in visible_frame, which this helper never
        // subtracts.
        let secondary = Rect::new(-1470.0, 0.0, 1470.0, 956.0);
        assert_eq!(
            window_local_rect(Rect::new(-1400.0, 10.0, 8.0, 64.0), secondary),
            Rect::new(70.0, 10.0, 8.0, 64.0)
        );

        // Points are scale-independent: a 2x backing store does not change the
        // local points.
        assert_eq!(
            window_local_rect(
                Rect::new(10.5, 20.25, 8.0, 64.0),
                Rect::new(0.0, 0.0, 1.0, 1.0)
            ),
            Rect::new(10.5, 20.25, 8.0, 64.0)
        );

        // The overlay covers `display.frame`, not `visible_frame`. A handle at
        // the visible-frame origin keeps the menu-bar offset instead of having
        // it subtracted away.
        let display_frame = Rect::new(0.0, 0.0, 1470.0, 956.0);
        let visible_frame = Rect::new(0.0, 25.0, 1470.0, 915.0);
        let handle = Rect::new(0.0, 25.0, 24.0, 18.0);
        assert_eq!(
            window_local_rect(handle, display_frame),
            Rect::new(0.0, 25.0, 24.0, 18.0)
        );
        assert_eq!(
            window_local_rect(handle, visible_frame),
            Rect::new(0.0, 0.0, 24.0, 18.0),
            "visible_frame would move the shape 25pt and is not the overlay frame"
        );
    }

    #[test]
    fn window_local_rects_keep_exact_boundaries_and_drop_duplicates() {
        let display = Rect::new(100.0, 50.0, 800.0, 600.0);
        let handles = [
            Rect::new(200.0, 150.0, 8.0, 64.0),
            Rect::new(200.0, 150.0, 8.0, 64.0),
            Rect::new(205.0, 150.0, 8.0, 64.0),
            Rect::new(600.0, 650.0, 64.0, 8.0),
        ];
        assert_eq!(
            window_local_rects(&handles, display),
            vec![
                Rect::new(100.0, 100.0, 8.0, 64.0),
                Rect::new(105.0, 100.0, 8.0, 64.0),
                Rect::new(500.0, 600.0, 64.0, 8.0),
            ]
        );
        assert!(window_local_rects(&[], display).is_empty());
    }

    #[test]
    fn appkit_layer_rect_flips_only_the_vertical_axis() {
        assert_eq!(
            appkit_layer_rect(Rect::new(10.0, 20.0, 30.0, 40.0), 800.0),
            Rect::new(10.0, 740.0, 30.0, 40.0)
        );
        assert_eq!(
            appkit_layer_rect(Rect::new(0.0, 0.0, 800.0, 600.0), 600.0),
            Rect::new(0.0, 0.0, 800.0, 600.0)
        );
    }

    #[derive(Default)]
    struct RecordingDiagnostics(std::cell::RefCell<Vec<DiagnosticEvent>>);

    impl DiagnosticsReporting for RecordingDiagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.0.borrow_mut().push(event);
        }
    }

    #[test]
    fn capability_conclusions_carry_the_status_and_reason() {
        let supported = RecordingDiagnostics::default();
        record_capability(&Ok(()), &supported);
        let events = supported.0.borrow();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, DiagnosticLevel::Notice);
        assert_eq!(
            events[0].fields.get("status").map(String::as_str),
            Some("supported")
        );
        assert_eq!(
            events[0].fields.get("selfCheck").map(String::as_str),
            Some("pass")
        );

        let unsupported = RecordingDiagnostics::default();
        record_capability(&Err("missing SLSSetWindowEventShape".into()), &unsupported);
        let events = unsupported.0.borrow();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, DiagnosticLevel::Error);
        assert_eq!(
            events[0].fields.get("status").map(String::as_str),
            Some("unsupported")
        );
        assert_eq!(
            events[0].fields.get("reason").map(String::as_str),
            Some("missing SLSSetWindowEventShape")
        );
    }

    #[test]
    fn private_symbols_are_available_on_the_supported_os() {
        // macOS 27 is the minimum supported version and research verified this
        // symbol set. A missing symbol is still a runtime `Unsupported`, never
        // a panic; this assertion makes the loss of the capability visible.
        super::api().expect("private input shape symbols");
    }
}
