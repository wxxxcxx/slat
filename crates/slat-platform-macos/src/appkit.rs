use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_signal, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
    dispatch_source_type_t,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSEvent, NSRunningApplication, NSScreen, NSWorkspace,
};
use objc2_core_foundation::CFUUID;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use slat_platform_api::legacy::{DisplayId, FrontmostApplication, Point, Rect, WindowWriteError};
use std::ffi::c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *mut CFUUID;
}

#[derive(Debug, Clone)]
pub(crate) struct AppKitDisplay {
    pub display_id: Option<DisplayId>,
    pub frame: Rect,
    pub visible_frame: Rect,
    pub menu_bar_height: f64,
    pub name: String,
    pub is_main: bool,
}

pub(crate) fn displays() -> Result<Vec<AppKitDisplay>, String> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| "display reads must run on the AppKit main thread".to_string())?;
    let screens = NSScreen::screens(marker);
    if screens.is_empty() {
        return Err("AppKit reported no screens".into());
    }
    let primary_frame = screens.objectAtIndex(0).frame();
    let primary_height = primary_frame.origin.y + primary_frame.size.height;
    let main_id = NSScreen::mainScreen(marker).map(|screen| screen.CGDirectDisplayID());
    let mut displays = Vec::with_capacity(screens.count());
    for index in 0..screens.count() {
        let screen = screens.objectAtIndex(index);
        let cg_display_id = screen.CGDirectDisplayID();
        let frame = screen.frame();
        let visible_frame = screen.visibleFrame();
        displays.push(AppKitDisplay {
            display_id: display_id(cg_display_id),
            frame: engine_rect(frame, primary_height),
            visible_frame: engine_rect(visible_frame, primary_height),
            menu_bar_height: frame.origin.y + frame.size.height
                - (visible_frame.origin.y + visible_frame.size.height),
            name: screen.localizedName().to_string(),
            is_main: main_id == Some(cg_display_id),
        });
    }
    Ok(displays)
}

/// Translate an engine-space rectangle (global, top-left, y down) into the
/// AppKit window-frame coordinates all overlay adapters share.
pub(crate) fn engine_rect_to_appkit(rect: Rect) -> NSRect {
    let flip_height = primary_display_height();
    NSRect::new(
        NSPoint::new(
            rect.origin.x,
            flip_height - rect.origin.y - rect.size.height,
        ),
        NSSize::new(rect.size.width, rect.size.height),
    )
}

pub(crate) fn appkit_rect_to_engine(rect: NSRect) -> Rect {
    let flip_height = primary_display_height();
    Rect::new(
        rect.origin.x,
        flip_height - rect.origin.y - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

pub(crate) fn primary_display_height() -> f64 {
    let marker = MainThreadMarker::new().expect("AppKit display geometry runs on the main thread");
    NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame()
        .size
        .height
}

pub(crate) fn pointer_location() -> Result<Point, String> {
    let marker = MainThreadMarker::new()
        .ok_or_else(|| "pointer reads must run on the AppKit main thread".to_string())?;
    let screens = NSScreen::screens(marker);
    let primary_frame = screens.objectAtIndex(0).frame();
    let flip_height = primary_frame.origin.y + primary_frame.size.height;
    let mouse = NSEvent::mouseLocation();
    Ok(Point::new(mouse.x, flip_height - mouse.y))
}

pub(crate) fn app_is_hidden(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|application| application.isHidden())
}

pub(crate) fn app_is_active(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|application| application.isActive())
}

/// One application's bundle identifier, read from AppKit.
///
/// `Err` means the fact could not be established (no running application
/// record for the pid); `Ok(None)` is the application's definite answer that it
/// has no bundle identifier. ADR-0032 keeps those two apart so a failed read
/// never becomes "this application has no id".
///
/// Callers share the window snapshot cache's per-pid generation through
/// `WindowReading::application_bundle_id`; this function is the only AppKit
/// read behind it.
pub(crate) fn bundle_identifier(pid: i32) -> Result<Option<String>, String> {
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .ok_or_else(|| format!("no running application for pid {pid}"))?;
    Ok(application
        .bundleIdentifier()
        .map(|identifier| identifier.to_string()))
}

/// The process identifier of the application the user is looking at.
///
/// AppKit maintains this without Accessibility: it keeps working when the
/// system-wide AX query for the focused application does not (see
/// `accessibility::focused_window`).
pub(crate) fn frontmost_application_pid() -> Option<i32> {
    let workspace = NSWorkspace::sharedWorkspace();
    let application = workspace.frontmostApplication()?;
    Some(application.processIdentifier())
}

/// The frontmost application's pid and bundle identifier, read from AppKit.
/// `None` means AppKit named no frontmost application.
pub(crate) fn frontmost_application() -> Option<FrontmostApplication> {
    let workspace = NSWorkspace::sharedWorkspace();
    let application = workspace.frontmostApplication()?;
    Some(FrontmostApplication {
        pid: application.processIdentifier(),
        bundle_identifier: application.bundleIdentifier().map(|id| id.to_string()),
        executable_name: application
            .executableURL()
            .and_then(|url| url.lastPathComponent())
            .map(|name| name.to_string()),
    })
}

/// Ask one running application to quit gracefully through AppKit. A missing
/// application record or a refused termination request is a platform error.
pub(crate) fn terminate_application(pid: i32) -> Result<(), WindowWriteError> {
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .ok_or_else(|| {
            WindowWriteError::Platform(format!("no running application for pid {pid}"))
        })?;
    if application.terminate() {
        Ok(())
    } else {
        Err(WindowWriteError::Platform(format!(
            "the application refused termination for pid {pid}"
        )))
    }
}

/// Options shared by both activation entry points, production and probe alike.
///
/// Activation never requests `ActivateAllWindows`: that option raises every
/// window of the target application, widening the side effect to windows in
/// other Spaces and letting macOS move the user there. Only the target window
/// should receive focus, and that is already achieved by the
/// `AXRaise` → `AXMain` → `AXFocused` sequence in `SystemWindowWriter::activate`.
/// See ADR-0026.
fn activation_options() -> NSApplicationActivationOptions {
    NSApplicationActivationOptions::empty()
}

pub(crate) fn activate_application_for_probe(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|application| application.activateWithOptions(activation_options()))
}

pub(crate) fn set_application_hidden(pid: i32, hidden: bool) -> Result<bool, String> {
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .ok_or_else(|| format!("no running application for pid {pid}"))?;
    if application.isHidden() == hidden {
        return Ok(true);
    }
    let accepted = if hidden {
        application.hide()
    } else {
        application.unhide()
    };
    Ok(accepted && application.isHidden() == hidden)
}

pub(crate) fn activate_application(pid: i32) -> bool {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .is_some_and(|application| application.activateWithOptions(activation_options()))
}

/// Retained signal sources for the lifetime of the AppKit main loop.
pub struct ExitSignalSources {
    _sources: Vec<DispatchRetained<DispatchSource>>,
}

/// Install SIGINT/SIGTERM as main-queue callbacks. The signals are ignored at
/// the POSIX default level so libdispatch coalesces them into one callback.
pub fn install_exit_signal_sources(
    handler: impl Fn(i32) + Clone + Send + 'static,
) -> Result<ExitSignalSources, String> {
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
    let queue = DispatchQueue::main();
    let mut sources = Vec::with_capacity(2);
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let source = unsafe {
            DispatchSource::new(
                std::ptr::addr_of!(_dispatch_source_type_signal) as dispatch_source_type_t,
                signal as usize,
                0,
                Some(queue),
            )
        };
        let callback = handler.clone();
        let block = RcBlock::new(move || callback(signal));
        unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&block)) };
        source.resume();
        sources.push(source);
    }
    Ok(ExitSignalSources { _sources: sources })
}

pub(crate) fn display_id(cg_display_id: u32) -> Option<DisplayId> {
    let uuid_pointer = unsafe { CGDisplayCreateUUIDFromDisplayID(cg_display_id) };
    let uuid = std::ptr::NonNull::new(uuid_pointer)?;
    let uuid = unsafe { objc2_core_foundation::CFRetained::from_raw(uuid) };
    CFUUID::new_string(None, Some(&uuid)).map(|string| DisplayId(string.to_string()))
}

fn engine_rect(rect: NSRect, primary_height: f64) -> Rect {
    Rect::new(
        rect.origin.x,
        primary_height - rect.origin.y - rect.size.height,
        rect.size.width,
        rect.size.height,
    )
}

#[allow(dead_code)]
const _: Option<*mut c_void> = None;

#[cfg(test)]
mod tests {
    use super::activation_options;
    use objc2_app_kit::NSApplicationActivationOptions;

    #[test]
    fn activation_options_do_not_request_all_windows() {
        let options = activation_options();
        assert!(
            !options.contains(NSApplicationActivationOptions::ActivateAllWindows),
            "activation must only raise the target window (ADR-0026)"
        );
        assert_eq!(
            options,
            NSApplicationActivationOptions::empty(),
            "activation carries no options"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationWindowLevel {
    Normal,
    Floating,
    /// `NSStatusWindowLevel` (above menu bar & Space-switch compositing layer,
    /// so one cross-Space Toast stays pinned on screen across Space slides).
    Status,
    BelowNormal(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationCollectionBehavior {
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
    /// `NSWindowCollectionBehaviorFullScreenAuxiliary`: the window may show
    /// over another application's native full-screen Space. False for every
    /// per-Space window (Overlay, Underlay, Proxy, Stand-in).
    pub full_screen_auxiliary: bool,
}
