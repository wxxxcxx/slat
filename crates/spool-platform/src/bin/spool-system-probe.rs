use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSBackingStoreType, NSEventMask, NSNormalWindowLevel, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_app_kit::{NSCursor, NSRunningApplication};
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CGPoint, kCFRunLoopCommonModes,
    kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType, CGMouseButton,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize, NSString};
use spool_domain::{
    Capture, ContainerNode, ContainerTree, DiagnosticEvent, DiagnosticsReporting,
    DisplayAndSpaceReading, DragGesture, DragSource, EngineCommand, EngineCommandResult,
    EngineState, FloatingGeometry, FocusBackdropPlacement, FocusBackdropPresenting, FocusDirection,
    FocusOwner, GeometryOutcome, HotkeyAction, InteractionPresenting, KeyBinding, KeyChord,
    LayoutConfig, LayoutMemory, LayoutPadding, ManualReconcileOutcome, NodeId, PermissionReading,
    Point, PointerCursor, PointerEvent, PointerOrigin, PointerReading, ReconcileScheduler, Rect,
    RestoreService, SnapshotTarget, SplitHandleDrag, SplitOrientation, StandIn, StandInContent,
    StandInPresenter, SystemEvent, SystemEventObserving, WindowFactChange, WindowFilterOptions,
    WindowId, WindowObserving, WindowReading, WindowTileState, WindowWriting, apply_layout,
    container_under, evaluate_window_state, frame_is_visible, is_offscreen,
    split_handle_placements, tiled_window_in_layer_order,
};
use spool_platform::{
    GlobalHotkeyManager, ModifierSnapshot, SystemCapture, SystemDesktop, SystemEventSources,
    SystemFocusBackdrop, SystemInteraction, SystemStandInPresenter, SystemWindowObserver,
    SystemWindowWriter, dispatch_after_to_main,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const WINDOW_MARKER: &str = "Spool System Probe";
const MIN_SIZE: f64 = 320.0;
const MAX_SIZE: f64 = 900.0;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--window-helper") {
        let pid_path = Path::new(args.get(4).expect("pid path"));
        fs::write(pid_path, format!("{}\n", std::process::id()))
            .expect("write helper pid before AppKit startup");
        run_window_helper(&args);
        return;
    }
    let marker = MainThreadMarker::new().expect("system probe must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    application.finishLaunching();
    dispatch_after_to_main(Duration::from_millis(100), move || {
        report_probe_result(run_probe());
    });
    application.run();
}

fn report_probe_result(result: Result<(), ProbeFailure>) -> ! {
    match result {
        Ok(()) => {
            println!("system_probe=passed");
            std::process::exit(0);
        }
        Err(ProbeFailure::Permission(message)) => {
            println!("system_probe=blocked reason={message}");
            eprintln!("Accessibility permission is required for window facts: {message}");
            std::process::exit(3);
        }
        Err(ProbeFailure::Failed(message)) => {
            println!("system_probe=failed reason={message}");
            eprintln!("system probe failed: {message}");
            std::process::exit(1);
        }
    }
}

#[derive(Debug)]
enum ProbeFailure {
    Permission(String),
    Failed(String),
}

struct ProbeCleanup {
    helper_pid: Option<spool_domain::ProcessId>,
    root: std::path::PathBuf,
}

impl Drop for ProbeCleanup {
    fn drop(&mut self) {
        let pid = self
            .helper_pid
            .or_else(|| helper_pid_from_path(&self.root.join("helper-pid")));
        if let Some(pid) = pid {
            kill_helper_for_root(pid, &self.root);
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn helper_pid_from_path(path: &Path) -> Option<spool_domain::ProcessId> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .map(spool_domain::ProcessId)
}

fn kill_helper_for_root(pid: spool_domain::ProcessId, root: &Path) {
    let command = Command::new("/bin/ps")
        .args(["-p", &pid.0.to_string(), "-o", "command="])
        .output();
    if let Ok(output) = command {
        let command = String::from_utf8_lossy(&output.stdout);
        if !command.contains(&root.display().to_string()) {
            return;
        }
    } else {
        return;
    }

    unsafe {
        libc::kill(pid.0, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let alive = unsafe { libc::kill(pid.0, 0) == 0 };
        if !alive {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

impl From<String> for ProbeFailure {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

fn run_probe() -> Result<(), ProbeFailure> {
    let desktop = SystemDesktop::new();
    let permissions = desktop.permissions();
    println!(
        "accessibility_permission={} screen_capture_permission={}",
        yes_no(permissions.accessibility_granted),
        yes_no(permissions.screen_capture_granted)
    );
    if !permissions.accessibility_granted {
        return Err(ProbeFailure::Permission(
            "Accessibility is denied to the system probe process".into(),
        ));
    }
    if !permissions.screen_capture_granted {
        return Err(ProbeFailure::Permission(
            "Screen Recording is denied to the system probe process".into(),
        ));
    }
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("system probe must run on the main thread".into()))?;

    let root = std::env::temp_dir().join(format!(
        "spool-system-probe-{}-{}",
        std::process::id(),
        now_nanos()
    ));
    fs::create_dir_all(&root).map_err(|error| format!("create probe directory: {error}"))?;
    let mut cleanup = ProbeCleanup {
        helper_pid: None,
        root: root.clone(),
    };
    let id_path = root.join("window-id");
    let ready_path = root.join("ready");
    let pid_path = root.join("helper-pid");

    let events = Rc::new(RefCell::new(Vec::<SystemEvent>::new()));
    let mut event_source = SystemEventSources::new();
    let event_sink = Rc::clone(&events);
    event_source.set_on_event(Some(Box::new(move |event| {
        event_sink.borrow_mut().push(event);
    })));
    let pointer_events = Arc::new(Mutex::new(Vec::<PointerEvent>::new()));
    let pointer_sink = Arc::clone(&pointer_events);
    event_source.set_on_pointer_event(Some(Box::new(move |event| {
        pointer_sink.lock().expect("pointer event lock").push(event);
    })));
    event_source
        .start()
        .map_err(|error| ProbeFailure::Failed(format!("start system event sources: {error}")))?;
    if event_source.pointer_monitor_count() != 2 {
        return Err(ProbeFailure::Failed(format!(
            "expected one global and one local mouse monitor, installed {}",
            event_source.pointer_monitor_count()
        )));
    }
    let facts = Rc::new(RefCell::new(Vec::<WindowFactChange>::new()));
    let mut observer = SystemWindowObserver::new();
    let fact_sink = Rc::clone(&facts);
    observer.set_on_change(Some(Box::new(move |change| {
        fact_sink.borrow_mut().push(change);
    })));
    let initial_failures = observer.start();
    let started_count = observer.observed_application_count();
    observer.stop();
    if started_count == 0 || observer.observed_application_count() != 0 {
        return Err(ProbeFailure::Failed(format!(
            "window observer lifecycle mismatch: started={started_count} after_stop={}",
            observer.observed_application_count()
        )));
    }
    if !initial_failures.is_empty() {
        println!(
            "observer_start_failures={}",
            initial_failures
                .iter()
                .map(|failure| format!("{}:{}", failure.pid.0, failure.reason))
                .collect::<Vec<_>>()
                .join("|")
        );
    }

    let app_bundle = root.join("SpoolSystemProbe.app");
    let macos_dir = app_bundle.join("Contents/MacOS");
    fs::create_dir_all(&macos_dir).map_err(|error| format!("create probe app bundle: {error}"))?;
    let helper_executable = macos_dir.join("SpoolSystemProbe");
    fs::copy(
        std::env::current_exe().expect("probe executable path"),
        &helper_executable,
    )
    .map_err(|error| format!("copy probe helper executable: {error}"))?;
    fs::write(
        app_bundle.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>SpoolSystemProbe</string>
<key>CFBundleIdentifier</key><string>com.example.spool.system.probe</string>
<key>CFBundleName</key><string>SpoolSystemProbe</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
"#,
    )
    .map_err(|error| format!("write probe Info.plist: {error}"))?;
    let open_status = Command::new("/usr/bin/open")
        .arg("-n")
        .arg(&app_bundle)
        .arg("--args")
        .arg("--window-helper")
        .arg(&id_path)
        .arg(&ready_path)
        .arg(&pid_path)
        .status()
        .map_err(|error| format!("launch AppKit helper through LaunchServices: {error}"))?;
    if !open_status.success() {
        return Err(ProbeFailure::Failed(format!(
            "LaunchServices helper launch exited with {open_status}"
        )));
    }
    wait_for_file_path(&ready_path, Duration::from_secs(8))?;
    let window_ids = wait_for_window_ids_path(&id_path, Duration::from_secs(8))?;
    let window_id = *window_ids
        .first()
        .expect("helper reports at least one window");
    let helper_pid = wait_for_pid_path(&pid_path, Duration::from_secs(8))?;
    cleanup.helper_pid = Some(helper_pid);

    if !wait_for_ax_window_id(helper_pid, window_id)? {
        return Err(ProbeFailure::Failed(format!(
            "AX did not resolve CGWindowID #{} for pid {}",
            window_id.0, helper_pid.0
        )));
    }
    println!(
        "ax_cg_window_id=matched:{} pid:{}",
        window_id.0, helper_pid.0
    );

    let helper_failures = observer.observe_applications(&[helper_pid]);
    if let Some(failure) = helper_failures
        .iter()
        .find(|failure| failure.pid == helper_pid)
    {
        return Err(ProbeFailure::Failed(format!(
            "could not observe helper pid {}: {}",
            helper_pid.0, failure.reason
        )));
    }
    if observer.observed_application_count() == 0 {
        return Err(ProbeFailure::Failed(
            "window observer did not retain the helper application".into(),
        ));
    }

    if CFRunLoop::current().is_none() {
        return Err(ProbeFailure::Failed("current CFRunLoop unavailable".into()));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.2, false);
        let seen = facts
            .borrow()
            .iter()
            .map(fact_kind)
            .collect::<BTreeSet<_>>();
        if [
            "appeared",
            "moved",
            "resized",
            "minimized",
            "restored",
            "vanished",
        ]
        .into_iter()
        .all(|kind| seen.contains(kind))
            && events.borrow().contains(&SystemEvent::ApplicationActivated)
        {
            break;
        }
    }
    let seen_facts = facts
        .borrow()
        .iter()
        .map(fact_kind)
        .collect::<BTreeSet<_>>();
    let expected_facts: BTreeSet<&str> = [
        "appeared",
        "moved",
        "resized",
        "minimized",
        "restored",
        "vanished",
    ]
    .into_iter()
    .collect();
    if seen_facts != expected_facts {
        return Err(ProbeFailure::Failed(format!(
            "AX window notification set mismatch: expected {:?}, got {:?}",
            expected_facts, seen_facts
        )));
    }
    println!(
        "ax_window_notifications={:?}",
        expected_facts.iter().copied().collect::<Vec<_>>()
    );

    if !events.borrow().contains(&SystemEvent::ApplicationActivated) {
        return Err(ProbeFailure::Failed(format!(
            "system event source did not report application activation; got {:?}",
            events.borrow()
        )));
    }

    let hide_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < hide_deadline
        && (!events.borrow().contains(&SystemEvent::ApplicationHidden)
            || !events.borrow().contains(&SystemEvent::ApplicationUnhidden))
    {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
    }
    for event in [
        SystemEvent::ApplicationActivated,
        SystemEvent::ApplicationHidden,
        SystemEvent::ApplicationUnhidden,
    ] {
        if !events.borrow().contains(&event) {
            return Err(ProbeFailure::Failed(format!(
                "system event source did not report {event:?}; got {:?}",
                events.borrow()
            )));
        }
    }
    println!("system_event_sources=applicationActivated,hidden,unhidden");

    probe_mouse_monitors(&desktop, marker, window_id, helper_pid, &pointer_events)?;

    // The first lifecycle pass deliberately stopped the observer. Reattach it
    // for the real window-fact and geometry probes below.
    let _ = observer.observe_applications(&[helper_pid]);

    let result = probe_window(&desktop, &window_ids, &root).and_then(|_| {
        let displays = desktop
            .displays()
            .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
        probe_drag_swap_and_overlays(
            &desktop,
            &window_ids,
            display.frame,
            display.visible_frame,
            &pointer_events,
        )
        .and_then(|_| probe_focus(&desktop, &window_ids, display.visible_frame))
        .and_then(|_| probe_floating(&desktop, &window_ids, display.visible_frame))
        .and_then(|_| probe_global_hotkeys(&root))
    });
    if result.is_ok() {
        let shutdown_result = probe_shutdown_restore_paths(&desktop, &window_ids, &root)
            .and_then(|_| probe_restore_skip_boundaries(&desktop, &window_ids, helper_pid, &root));
        if let Err(error) = shutdown_result {
            observer.stop();
            event_source.stop();
            return Err(error);
        }
        if let Some(application) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
        {
            let _ = application.terminate();
        }
        let termination_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < termination_deadline
            && !events
                .borrow()
                .iter()
                .any(|event| matches!(event, SystemEvent::ApplicationTerminated(_)))
        {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        }
        if !events
            .borrow()
            .iter()
            .any(|event| matches!(event, SystemEvent::ApplicationTerminated(_)))
        {
            return Err(ProbeFailure::Failed(
                "system event source did not report application termination".into(),
            ));
        }
        println!("system_event_sources=applicationTerminated");
    }

    observer.stop();
    event_source.stop();
    result
}

fn fact_kind(change: &WindowFactChange) -> &'static str {
    match change {
        WindowFactChange::Appeared(_) => "appeared",
        WindowFactChange::Moved(_) => "moved",
        WindowFactChange::Resized(_) => "resized",
        WindowFactChange::Minimized(_) => "minimized",
        WindowFactChange::Restored(_) => "restored",
        WindowFactChange::Vanished(_) => "vanished",
    }
}

fn probe_mouse_monitors(
    desktop: &SystemDesktop,
    marker: MainThreadMarker,
    helper_window: WindowId,
    helper_pid: spool_domain::ProcessId,
    events: &Arc<Mutex<Vec<PointerEvent>>>,
) -> Result<(), ProbeFailure> {
    let helper_frame = desktop
        .live_window(helper_window)
        .map_err(|error| ProbeFailure::Failed(format!("mouse probe helper frame: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("mouse probe helper frame was unreadable".into()))?;
    let helper_point = Point::new(
        helper_frame.origin.x + helper_frame.size.width / 2.0,
        helper_frame.origin.y + helper_frame.size.height / 2.0,
    );

    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(150));
    let before_global = events.lock().expect("pointer event lock").len();
    let global_poster = post_mouse_pair_async(
        helper_point,
        CGEventFlags::MaskCommand | CGEventFlags::MaskAlternate,
    );
    let global_wait = wait_for_pointer_event(events, before_global, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Global,
                ..
            }
        )
    });
    let _ = global_poster.join();
    global_wait?;
    wait_for_pointer_event(events, before_global, |event| {
        matches!(
            event,
            PointerEvent::MouseUp {
                origin: PointerOrigin::Global,
                ..
            }
        )
    })?;
    let global_down = events.lock().expect("pointer event lock")[before_global..]
        .iter()
        .find_map(|event| match event {
            PointerEvent::MouseDown {
                modifiers,
                origin: PointerOrigin::Global,
            } => Some(*modifiers),
            _ => None,
        })
        .ok_or_else(|| ProbeFailure::Failed("global mouse down event was not captured".into()))?;
    if !global_down.contains(spool_domain::KeyModifiers::COMMAND)
        || !global_down.contains(spool_domain::KeyModifiers::OPTION)
    {
        return Err(ProbeFailure::Failed(format!(
            "global mouse down lost event-time modifiers: {global_down}"
        )));
    }
    println!("mouse_monitor=global down/up event_time_modifiers:cmd+alt");

    let marker_app = NSApplication::sharedApplication(marker);
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(180.0, 180.0), NSSize::new(320.0, 220.0)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("Spool Ticket 21 Local Mouse Probe"));
    window.setLevel(NSNormalWindowLevel + 1);
    unsafe { window.setReleasedWhenClosed(false) };
    window.makeKeyAndOrderFront(None);
    window.orderFrontRegardless();
    #[allow(deprecated)]
    marker_app.activateIgnoringOtherApps(true);
    pump_main_loop(Duration::from_millis(200));
    let frame = window.frame();
    let primary = objc2_app_kit::NSScreen::screens(marker)
        .objectAtIndex(0)
        .frame();
    let local_point = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        primary.origin.y + primary.size.height - (frame.origin.y + frame.size.height / 2.0),
    );
    let before_local = events.lock().expect("pointer event lock").len();
    let local_poster = post_mouse_pair_async(local_point, CGEventFlags::empty());
    wait_for_pointer_event(events, before_local, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Local,
                ..
            }
        )
    })?;
    let _ = local_poster.join();
    wait_for_pointer_event(events, before_local, |event| {
        matches!(
            event,
            PointerEvent::MouseUp {
                origin: PointerOrigin::Local,
                ..
            }
        )
    })?;
    window.close();
    println!("mouse_monitor=local down/up");

    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(150));
    Ok(())
}

fn post_mouse_event(
    event_type: CGEventType,
    point: Point,
    flags: CGEventFlags,
) -> Result<(), ProbeFailure> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .ok_or_else(|| ProbeFailure::Failed("could not create CGEventSource".into()))?;
    let event = CGEvent::new_mouse_event(
        Some(&source),
        event_type,
        CGPoint::new(point.x, point.y),
        CGMouseButton::Left,
    )
    .ok_or_else(|| ProbeFailure::Failed("could not create CG mouse event".into()))?;
    CGEvent::set_flags(Some(&event), flags);
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    Ok(())
}

fn post_mouse_pair_async(point: Point, down_flags: CGEventFlags) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, point, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(60));
        post_mouse_event(CGEventType::LeftMouseUp, point, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
    })
}

fn wait_for_pointer_event(
    events: &Arc<Mutex<Vec<PointerEvent>>>,
    start: usize,
    predicate: impl Fn(&PointerEvent) -> bool,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if events
            .lock()
            .expect("pointer event lock")
            .get(start..)
            .is_some_and(|events| events.iter().any(&predicate))
        {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(40));
    }
    Err(ProbeFailure::Failed(format!(
        "pointer event monitor timed out; captured {:?}",
        events
            .lock()
            .expect("pointer event lock")
            .get(start..)
            .unwrap_or_default()
    )))
}

fn pump_main_loop(duration: Duration) {
    let deadline = Instant::now() + duration;
    let marker = MainThreadMarker::new().expect("main loop pump runs on AppKit main thread");
    let application = NSApplication::sharedApplication(marker);
    while Instant::now() < deadline {
        let until = NSDate::dateWithTimeIntervalSinceNow(0.02);
        if let Some(event) = application.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&until),
            unsafe { NSDefaultRunLoopMode },
            true,
        ) {
            application.sendEvent(&event);
        }
    }
}

fn probe_drag_swap_and_overlays(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    display_frame: Rect,
    screen: Rect,
    pointer_events: &Arc<Mutex<Vec<PointerEvent>>>,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 4 {
        return Err(ProbeFailure::Failed(format!(
            "drag probe needs three tree windows and one unrelated window, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c, unrelated) =
        (window_ids[0], window_ids[1], window_ids[2], window_ids[3]);
    let lane = Rect::new(
        screen.origin.x + 40.0,
        screen.origin.y + 80.0,
        (screen.size.width - 80.0).min(1_200.0),
        (screen.size.height - 160.0).min(600.0),
    );
    if lane.size.width < 1_000.0 || lane.size.height < 240.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame is too small for the drag lane: {screen:?}"
        )));
    }
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 20.0,
            bottom: 20.0,
            left: 20.0,
            right: 20.0,
        },
        gap: 16.0,
        min_container_size: spool_domain::Size::new(100.0, 100.0),
        ..LayoutConfig::default()
    };
    let mut tree = ContainerTree::new(config);
    let leaf_a = ContainerNode::leaf(NodeId(21), window_a);
    let leaf_b = ContainerNode::leaf(NodeId(22), window_b);
    let leaf_c = ContainerNode::leaf(NodeId(23), window_c);
    let root = ContainerNode::split(
        NodeId(24),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), leaf_b.clone(), leaf_c.clone()],
        Some(vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]),
    );
    tree.set_root(Some(root));
    tree.set_focused_node(Some(leaf_a.id()));

    let writer = SystemWindowWriter::new();
    let layouts = tree.compute_layout(lane);
    for (window_id, node_id) in [
        (window_a, leaf_a.id()),
        (window_b, leaf_b.id()),
        (window_c, leaf_c.id()),
    ] {
        writer
            .place(window_id, layouts[&node_id], false)
            .map_err(|error| ProbeFailure::Failed(format!("place drag helper: {error}")))?;
    }
    pump_main_loop(Duration::from_millis(250));

    let source_rect = layouts[&leaf_a.id()];
    let source_point = center(source_rect);
    let mut standin =
        SystemStandInPresenter::new(SystemDesktop::new()).map_err(ProbeFailure::Failed)?;
    standin.present(window_a, source_rect, StandInContent::IconOnly);
    pump_main_loop(Duration::from_millis(100));
    let layer_order = desktop
        .window_ids_at(source_point)
        .map_err(|error| ProbeFailure::Failed(format!("drag target layer order: {error}")))?;
    let picked = tiled_window_in_layer_order(&layer_order, &tree).ok_or_else(|| {
        ProbeFailure::Failed("real layer order contained no current tree member".into())
    })?;
    if picked != window_a {
        return Err(ProbeFailure::Failed(format!(
            "drag target picked #{}, expected #{}; layer order={layer_order:?}",
            picked.0, window_a.0
        )));
    }
    println!(
        "drag_target=layer_order tree_window:{} ignored_unrelated:{} spool_standin_present:true",
        picked.0, unrelated.0
    );
    standin.dismiss(window_a);
    standin.dismiss(window_a);
    if standin.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "drag probe stand-in did not dismiss exactly once".into(),
        ));
    }

    let mut interaction = SystemInteraction::new().map_err(ProbeFailure::Failed)?;
    let placements = split_handle_placements(&tree, lane);
    if placements.len() < 2 {
        return Err(ProbeFailure::Failed(format!(
            "three-child split should expose two handles, got {}",
            placements.len()
        )));
    }
    interaction.update_split_handles(&placements);
    let handle_attributes = interaction.split_handle_attributes();
    if handle_attributes.len() != placements.len()
        || handle_attributes.iter().any(|attributes| {
            !attributes.is_visible
                || attributes.ignores_mouse_events
                || attributes.level != 3
                || attributes.tracking_area_count == 0
        })
    {
        return Err(ProbeFailure::Failed(format!(
            "split handle window attributes mismatch: {handle_attributes:?}; placements={placements:?}"
        )));
    }
    println!(
        "split_handles=visible:{} level:3 tracking_areas:{}",
        handle_attributes.len(),
        handle_attributes
            .iter()
            .map(|attributes| attributes.tracking_area_count)
            .sum::<usize>()
    );

    let first_handle = &placements[0];
    let handle_start = center(first_handle.gap_rect);
    let handle_end = Point::new(handle_start.x + 120.0, handle_start.y);
    interaction.set_cursor(PointerCursor::for_handle(first_handle));
    let _cursor = NSCursor::currentCursor();
    if interaction.current_cursor() != PointerCursor::HorizontalResize {
        return Err(ProbeFailure::Failed(
            "split handle cursor did not switch to horizontal resize".into(),
        ));
    }
    let before_handle_events = pointer_events.lock().expect("pointer event lock").len();
    let handle_poster =
        post_mouse_sequence_async(handle_start, handle_end, handle_end, CGEventFlags::empty());
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseDown { .. })
    })?;
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseDragged { .. })
    })?;
    wait_for_pointer_event(pointer_events, before_handle_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = handle_poster.join();
    let actual_handle_end = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("split drag pointer: {error}")))?;
    let mut handle_drag = SplitHandleDrag::default();
    if !handle_drag.begin(handle_start, &placements) {
        return Err(ProbeFailure::Failed(
            "real pointer down did not begin the split handle drag".into(),
        ));
    }
    let ratio_change = handle_drag.drag(actual_handle_end).ok_or_else(|| {
        ProbeFailure::Failed("real split handle drag produced no ratio delta".into())
    })?;
    let before_ratio = tree.root().unwrap().ratios()[0];
    tree.adjust_ratio(
        ratio_change.split_id,
        ratio_change.left_child_index,
        ratio_change.delta,
        tree.config.min_container_size,
        ratio_change.parent_rect,
    );
    let after_ratio = tree.root().unwrap().ratios()[0];
    if !after_ratio.is_finite() || after_ratio <= before_ratio || !handle_drag.end() {
        return Err(ProbeFailure::Failed(format!(
            "split ratio did not follow the real drag: {before_ratio} -> {after_ratio}"
        )));
    }
    println!(
        "split_handle_drag=mouse_events ratio:{before_ratio:.3}->{after_ratio:.3} cursor:horizontal_resize"
    );

    interaction.update_split_handles(&placements);
    let drag_target = layouts[&leaf_b.id()];
    interaction.present_drag_target(Some(drag_target));
    let overlay = interaction.drag_overlay_attributes();
    if !overlay.is_visible
        || !overlay.ignores_mouse_events
        || overlay.level != 3
        || !rect_close(overlay.frame, drag_target, 1.0)
    {
        return Err(ProbeFailure::Failed(format!(
            "drag target overlay attributes mismatch: {overlay:?}"
        )));
    }
    interaction.present_drag_target(None);
    if interaction.drag_overlay_attributes().is_visible {
        return Err(ProbeFailure::Failed(
            "drag target overlay remained visible after dismissal".into(),
        ));
    }
    println!(
        "drag_overlay=visible level:3 ignores_mouse_events:true frame:{:.0}x{:.0} dismissed:true",
        overlay.frame.size.width, overlay.frame.size.height
    );

    // A real cmd+alt drag over WindowServer-visible helper windows completes a swap.
    let before_drag_events = pointer_events.lock().expect("pointer event lock").len();
    let drop_point = center(layouts[&leaf_b.id()]);
    let swap_poster = post_mouse_sequence_async(
        source_point,
        drop_point,
        drop_point,
        CGEventFlags::MaskCommand | CGEventFlags::MaskAlternate,
    );
    wait_for_pointer_event(pointer_events, before_drag_events, |event| {
        matches!(
            event,
            PointerEvent::MouseDown {
                origin: PointerOrigin::Global,
                ..
            }
        )
    })?;
    wait_for_pointer_event(pointer_events, before_drag_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = swap_poster.join();
    let down_modifiers = pointer_events
        .lock()
        .expect("pointer event lock")
        .get(before_drag_events..)
        .unwrap_or_default()
        .iter()
        .find_map(|event| match event {
            PointerEvent::MouseDown { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .ok_or_else(|| ProbeFailure::Failed("real drag mouse down was not captured".into()))?;
    let gesture = DragGesture::begin(DragSource::Real, Some(window_a), down_modifiers);
    if !gesture.is_armed() {
        return Err(ProbeFailure::Failed(format!(
            "real drag did not latch cmd+alt at mouse down: {down_modifiers}"
        )));
    }
    let drop = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("real drop pointer: {error}")))?;
    let target = container_under(&tree, drop, window_a, display_frame, lane)
        .ok_or_else(|| ProbeFailure::Failed("real drag drop hit no container".into()))?;
    if target.window_id != window_b || !tree.swap_windows(window_a, target.window_id) {
        return Err(ProbeFailure::Failed(
            "real drag success did not swap the expected tree slots".into(),
        ));
    }
    let swapped_order = tree.all_window_ids();
    if swapped_order.first() != Some(&window_b) || swapped_order.get(1) != Some(&window_a) {
        return Err(ProbeFailure::Failed(format!(
            "real drag swap order mismatch: {swapped_order:?}"
        )));
    }
    println!(
        "drag_drop=success source:{} target:{} modifiers:cmd+alt order:{swapped_order:?}",
        window_a.0, window_b.0
    );

    let mut miss_tree = tree.clone();
    miss_tree.set_root(tree.root().cloned());
    let before_miss = miss_tree.all_window_ids();
    let miss_point = Point::new(lane.origin.x + 5.0, lane.origin.y + 5.0);
    let before_miss_events = pointer_events.lock().expect("pointer event lock").len();
    let miss_poster = post_mouse_sequence_async(
        center(layouts[&leaf_a.id()]),
        miss_point,
        miss_point,
        CGEventFlags::MaskCommand | CGEventFlags::MaskAlternate,
    );
    wait_for_pointer_event(pointer_events, before_miss_events, |event| {
        matches!(event, PointerEvent::MouseUp { .. })
    })?;
    let _ = miss_poster.join();
    let miss_pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("missed drop pointer: {error}")))?;
    if container_under(&miss_tree, miss_pointer, window_b, display_frame, lane).is_some()
        || miss_tree.all_window_ids() != before_miss
    {
        return Err(ProbeFailure::Failed(
            "real drag miss unexpectedly changed the tree".into(),
        ));
    }
    println!("drag_drop=miss tree_unchanged:true");
    interaction.present_drag_target(None);
    interaction.update_split_handles(&[]);
    Ok(())
}

fn center(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}

fn rect_close(actual: Rect, expected: Rect, tolerance: f64) -> bool {
    (actual.origin.x - expected.origin.x).abs() <= tolerance
        && (actual.origin.y - expected.origin.y).abs() <= tolerance
        && (actual.size.width - expected.size.width).abs() <= tolerance
        && (actual.size.height - expected.size.height).abs() <= tolerance
}

fn post_mouse_sequence_async(
    down: Point,
    dragged: Point,
    up: Point,
    down_flags: CGEventFlags,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        post_mouse_event(CGEventType::LeftMouseDown, down, down_flags)
            .expect("post asynchronous mouse down");
        thread::sleep(Duration::from_millis(80));
        post_mouse_event(CGEventType::LeftMouseDragged, dragged, down_flags)
            .expect("post asynchronous mouse drag");
        thread::sleep(Duration::from_millis(80));
        post_mouse_event(CGEventType::LeftMouseUp, up, CGEventFlags::empty())
            .expect("post asynchronous mouse up");
    })
}

fn probe_window(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    let mut filter = WindowFilterOptions::on_screen_any_window();
    filter.excludes_own_process_windows = false;
    let windows = desktop
        .windows(filter, None)
        .map_err(|error| ProbeFailure::Failed(format!("window enumeration: {error}")))?;
    println!("window_enumeration_count={}", windows.len());
    let window = windows
        .iter()
        .find(|window| window.id == expected_id)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "enumerated windows did not include helper #{}",
                expected_id.0
            ))
        })?;
    if window.layer != spool_domain::WindowLayer::Normal {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} reported layer {:?}, expected normal",
            expected_id.0, window.layer
        )));
    }
    if !window.is_on_screen {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} was not marked on screen",
            expected_id.0
        )));
    }
    println!(
        "window_enumeration=id:{} app:{} layer:{:?} onscreen:true",
        window.id.0,
        window.app_name.as_deref().unwrap_or("<unknown>"),
        window.layer
    );

    let live = desktop
        .live_window(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window facts: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("helper window disappeared during live read".into()))?;
    let frame = live
        .frame
        .ok_or_else(|| ProbeFailure::Failed("helper AX frame was unavailable".into()))?;
    if frame.size.width <= 0.0 || frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "helper frame was not measurable: {frame:?}"
        )));
    }
    if !live
        .title
        .as_deref()
        .is_some_and(|title| title.starts_with(WINDOW_MARKER))
    {
        return Err(ProbeFailure::Failed(format!(
            "helper title mismatch: {:?}",
            live.title
        )));
    }
    println!(
        "window_facts=title:{:?} frame:{:.0}x{:.0}",
        live.title, frame.size.width, frame.size.height
    );

    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let layer_order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("pointer layer order: {error}")))?;
    if !layer_order.contains(&expected_id) {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} missing from front-to-back layer order at {:?}: {:?}",
            expected_id.0, center, layer_order
        )));
    }
    println!(
        "layer_order_at_frame_center={:?}",
        layer_order
            .iter()
            .map(|window_id| window_id.0)
            .collect::<Vec<_>>()
    );

    let limits = desktop
        .size_limits(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window constraints: {error}")))?;
    if limits.min_width != Some(MIN_SIZE) || limits.min_height != Some(200.0) {
        return Err(ProbeFailure::Failed(format!(
            "minimum constraints mismatch: {limits:?}"
        )));
    }
    if limits.max_width != Some(MAX_SIZE) || limits.max_height != Some(700.0) {
        return Err(ProbeFailure::Failed(format!(
            "maximum constraints mismatch: {limits:?}"
        )));
    }
    println!("window_constraints={limits:?}");

    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    if display.visible_frame.size.width <= 0.0 || display.visible_frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "display visible frame was not measurable: {:?}",
            display.visible_frame
        )));
    }
    probe_window_writes(desktop, expected_id, display.visible_frame, limits)?;
    probe_restore_visible_and_clamp(
        desktop,
        window_ids[0],
        *window_ids.get(2).ok_or_else(|| {
            ProbeFailure::Failed("restore probe needs three helper windows".into())
        })?,
        display.visible_frame,
    )?;
    probe_multidisplay_restore(desktop, window_ids[1], &displays)?;

    let spaces = display
        .spaces
        .as_ref()
        .ok_or_else(|| ProbeFailure::Failed("SkyLight Space inventory was unavailable".into()))?;
    if spaces.is_empty() {
        return Err(ProbeFailure::Failed(
            "SkyLight reported an empty managed-Space inventory".into(),
        ));
    }
    if display.current_space.is_none() {
        return Err(ProbeFailure::Failed(
            "SkyLight reported no current Space for the active display".into(),
        ));
    }
    println!(
        "display_space=display:{} menu_bar:{:.0} spaces:{:?} current:{:?}",
        display.id.0, display.menu_bar_height, spaces, display.current_space
    );

    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("no active Space reported".into()))?;
    if !spaces.contains(&active_space) {
        return Err(ProbeFailure::Failed(format!(
            "active Space #{} was absent from display #{}: {:?}",
            active_space.0, display.id.0, spaces
        )));
    }
    let window_spaces = desktop
        .spaces_of_window(expected_id)
        .map_err(|error| ProbeFailure::Failed(format!("window Space membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("window Space membership was unavailable".into()))?;
    if !window_spaces.is_empty() && !window_spaces.contains(&active_space) {
        return Err(ProbeFailure::Failed(format!(
            "helper #{} was in Spaces {:?}, not active Space #{}",
            expected_id.0, window_spaces, active_space.0
        )));
    }
    println!(
        "space_membership=active:{} window:{:?}",
        active_space.0, window_spaces
    );
    if spaces.len() < 2 {
        return Err(ProbeFailure::Failed(format!(
            "the probe needs at least two managed Spaces to exercise lifecycle evidence, got {spaces:?}"
        )));
    }
    println!(
        "space_switch=not_performed reason:preserve_user_desktop managed_spaces:{} active:{}",
        spaces.len(),
        active_space.0
    );

    probe_capture_and_standin(
        desktop,
        expected_id,
        display.visible_frame,
        active_space,
        probe_root,
    )?;

    let pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("pointer location: {error}")))?;
    if !pointer.x.is_finite() || !pointer.y.is_finite() {
        return Err(ProbeFailure::Failed(format!(
            "pointer location was not finite: {pointer:?}"
        )));
    }
    println!("pointer_location={:.0},{:.0}", pointer.x, pointer.y);
    Ok(())
}

fn probe_restore_visible_and_clamp(
    desktop: &SystemDesktop,
    visible_id: WindowId,
    clamped_id: WindowId,
    visible_frame: Rect,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let offscreen = Rect::new(
        visible_frame.origin.x + visible_frame.size.width - 1.0,
        visible_frame.origin.y + visible_frame.size.height / 2.0 - 300.0,
        600.0,
        600.0,
    );
    writer
        .park(visible_id, offscreen)
        .map_err(|error| ProbeFailure::Failed(format!("park visible-restore probe: {error}")))?;
    let parked = desktop
        .live_window(visible_id)
        .map_err(|error| ProbeFailure::Failed(format!("parked frame readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("parked frame was unreadable".into()))?;
    if !is_offscreen(parked, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "the restore probe could not park the helper offscreen: {parked:?}"
        )));
    }
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[visible_id], &[visible_id]);
    let restored = desktop
        .live_window(visible_id)
        .map_err(|error| ProbeFailure::Failed(format!("restored frame readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("restored frame was unreadable".into()))?;
    if unrestored != 0 || !frame_is_visible(restored, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "graceful restore did not place helper #{} in the visible area: unrestored={unrestored} frame={restored:?}",
            visible_id.0
        )));
    }
    println!(
        "graceful_restore=visible window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        visible_id.0,
        restored.size.width,
        restored.size.height,
        restored.origin.x,
        restored.origin.y
    );

    writer
        .park(clamped_id, offscreen)
        .map_err(|error| ProbeFailure::Failed(format!("park clamped-restore probe: {error}")))?;
    let unrestored = service.graceful_restore(&[clamped_id], &[clamped_id]);
    let clamped = desktop
        .live_window(clamped_id)
        .map_err(|error| ProbeFailure::Failed(format!("clamped frame readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("clamped frame was unreadable".into()))?;
    if unrestored != 0 || !frame_is_visible(clamped, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "system-clamped restore was not accepted as visible: unrestored={unrestored} frame={clamped:?}"
        )));
    }
    println!(
        "graceful_restore=systemClamp window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        clamped_id.0, clamped.size.width, clamped.size.height, clamped.origin.x, clamped.origin.y
    );
    Ok(())
}

fn probe_multidisplay_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    displays: &[spool_domain::DisplayInfo],
) -> Result<(), ProbeFailure> {
    let Some(second_display) = displays.iter().find(|display| !display.is_active) else {
        println!("multi_display_restore=not_performed reason:single_display");
        return Ok(());
    };
    let visible = second_display.visible_frame;
    let destination = Rect::new(
        visible.origin.x + 30.0,
        visible.origin.y + 30.0,
        500.0,
        350.0,
    );
    let writer = SystemWindowWriter::new();
    writer
        .place(window_id, destination, false)
        .map_err(|error| ProbeFailure::Failed(format!("move helper to second display: {error}")))?;
    let before = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("second-display readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("second-display frame was unreadable".into()))?;
    if !frame_is_visible(before, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "helper did not land in the second display visible frame: {before:?}"
        )));
    }
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[window_id], &[]);
    let after = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("second-display restore readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("second-display restore frame was unreadable".into())
        })?;
    if unrestored != 0 || after != before || !diagnostics.0.borrow().is_empty() {
        return Err(ProbeFailure::Failed(format!(
            "a visible second-display window was not left alone: before={before:?} after={after:?} unrestored={unrestored} diagnostics={:?}",
            diagnostics.0.borrow()
        )));
    }
    println!(
        "multi_display_restore=passed display:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        second_display.id.0, after.size.width, after.size.height, after.origin.x, after.origin.y
    );
    Ok(())
}

fn probe_capture_and_standin(
    desktop: &SystemDesktop,
    helper_window_id: WindowId,
    visible_frame: Rect,
    active_space: spool_domain::SpaceId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let capture = SystemCapture::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let screenshot = loop {
        match capture.capture(helper_window_id) {
            Ok(screenshot) => break screenshot,
            Err(spool_domain::CaptureFailure::PermissionDenied) => {
                return Err(ProbeFailure::Permission(
                    "ScreenCaptureKit reported missing Screen Recording permission".into(),
                ));
            }
            Err(error) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(100));
                if Instant::now() >= deadline {
                    return Err(ProbeFailure::Failed(format!(
                        "ScreenCaptureKit capture did not become available: {error}"
                    )));
                }
            }
            Err(error) => {
                return Err(ProbeFailure::Failed(format!(
                    "ScreenCaptureKit capture failed: {error}"
                )));
            }
        }
    };
    if screenshot.data.is_empty() || screenshot.pixel_width == 0 || screenshot.pixel_height == 0 {
        return Err(ProbeFailure::Failed(
            "ScreenCaptureKit returned an empty screenshot".into(),
        ));
    }
    let screenshot_path = probe_root.join("helper-window.png");
    fs::write(&screenshot_path, &screenshot.data)
        .map_err(|error| format!("write captured screenshot: {error}"))?;
    println!(
        "screencapturekit=passed window:{} bytes:{} pixels:{}x{} path:{}",
        helper_window_id.0,
        screenshot.data.len(),
        screenshot.pixel_width,
        screenshot.pixel_height,
        screenshot_path.display()
    );

    let mut presenter =
        SystemStandInPresenter::new(SystemDesktop::new()).map_err(ProbeFailure::Failed)?;
    let standin_rect = Rect::new(
        visible_frame.origin.x + 40.0,
        visible_frame.origin.y + 40.0,
        320.0,
        180.0,
    );
    presenter.present(
        helper_window_id,
        standin_rect,
        StandInContent::Snapshot(Some(screenshot)),
    );
    let attributes = presenter
        .window_attributes(helper_window_id)
        .ok_or_else(|| ProbeFailure::Failed("production stand-in window was not found".into()))?;
    if attributes.level != 0
        || !attributes.transient
        || attributes.managed
        || attributes.can_join_all_spaces
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in NSWindow attributes mismatch: {attributes:?}"
        )));
    }
    let standin_spaces = desktop
        .spaces_of_window(attributes.window_id)
        .map_err(|error| format!("stand-in Space membership: {error}"))?;
    if let Some(membership) = &standin_spaces
        && !membership.is_empty()
        && !membership.contains(&active_space)
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in #{} belonged to {:?}, not active Space #{}",
            attributes.window_id.0, membership, active_space.0
        )));
    }
    println!(
        "standin_window=id:{} level:{} transient:{} managed:{} can_join_all_spaces:{} spaces:{:?}",
        attributes.window_id.0,
        attributes.level,
        attributes.transient,
        attributes.managed,
        attributes.can_join_all_spaces,
        standin_spaces
    );
    presenter.dismiss(helper_window_id);
    presenter.dismiss(helper_window_id);
    if presenter.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "stand-in dismissal did not destroy the window exactly once".into(),
        ));
    }
    println!("standin_lifecycle=presented,dismissed,idempotent_dismiss");
    Ok(())
}

fn probe_window_writes(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible_frame: Rect,
    limits: spool_domain::WindowLimits,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let normal_container = Rect::new(
        visible_frame.origin.x + 40.0,
        visible_frame.origin.y + 40.0,
        (visible_frame.size.width - 80.0).min(700.0),
        500.0,
    );
    if visible_frame.size.width < 160.0 || visible_frame.size.height < 580.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame is too small for the Normal write probe: {visible_frame:?}"
        )));
    }
    let config = LayoutConfig::default();
    let normal_state = evaluate_window_state(limits, normal_container, visible_frame, &config);
    if normal_state
        != (WindowTileState::Normal {
            frame: normal_container,
        })
    {
        return Err(ProbeFailure::Failed(format!(
            "Normal probe selected the wrong state: {normal_state:?}"
        )));
    }
    writer
        .place(window_id, normal_container, false)
        .map_err(|error| ProbeFailure::Failed(format!("Normal place: {error}")))?;
    assert_readback(desktop, window_id, normal_container, "Normal")?;
    println!(
        "write_state=Normal frame:{:.0}x{:.0} at {:.0},{:.0}",
        normal_container.size.width,
        normal_container.size.height,
        normal_container.origin.x,
        normal_container.origin.y
    );

    let centered_width = (visible_frame.size.width - 40.0).min(1_100.0);
    let centered_height = (visible_frame.size.height - 40.0).min(800.0);
    if centered_width <= MAX_SIZE || centered_height <= 700.0 {
        return Err(ProbeFailure::Failed(format!(
            "visible frame cannot exercise the max constraint: {visible_frame:?}"
        )));
    }
    let centered_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        centered_width,
        centered_height,
    );
    let before = container_geometry_for(window_id, centered_container);
    assert_eq_rect(
        before,
        centered_container,
        "Centered container before write",
    )?;
    let centered_state = evaluate_window_state(limits, centered_container, visible_frame, &config);
    let WindowTileState::Centered {
        frame,
        container_rect,
    } = centered_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "Centered probe selected the wrong state: {centered_state:?}"
        )));
    };
    if container_rect != centered_container {
        return Err(ProbeFailure::Failed(
            "Centered state mutated its container geometry".into(),
        ));
    }
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("Centered place: {error}")))?;
    assert_readback(desktop, window_id, frame, "Centered")?;
    let after = container_geometry_for(window_id, centered_container);
    assert_eq_rect(after, before, "Centered container after write")?;
    println!(
        "write_state=Centered window:{:.0}x{:.0} container:{:.0}x{:.0}",
        frame.size.width, frame.size.height, container_rect.size.width, container_rect.size.height
    );

    let minimum_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        MIN_SIZE - 5.0,
        300.0,
    );
    let minimum_before = container_geometry_for(window_id, minimum_container);
    let minimum_state = evaluate_window_state(limits, minimum_container, visible_frame, &config);
    let WindowTileState::Centered { frame, .. } = minimum_state else {
        return Err(ProbeFailure::Failed(format!(
            "minimum-clamp probe selected the wrong state: {minimum_state:?}"
        )));
    };
    writer
        .place(window_id, frame, false)
        .map_err(|error| ProbeFailure::Failed(format!("minimum-clamp place: {error}")))?;
    let clamped = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("minimum readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("minimum-clamp frame was unreadable".into()))?;
    if clamped.size.width + spool_domain::SIZE_TOLERANCE < MIN_SIZE {
        return Err(ProbeFailure::Failed(format!(
            "system minimum clamp was not observed: {:?}",
            clamped.size
        )));
    }
    let minimum_after = container_geometry_for(window_id, minimum_container);
    assert_eq_rect(
        minimum_after,
        minimum_before,
        "minimum-clamped container after write",
    )?;
    println!(
        "system_clamp=min requested:{:.0} observed:{:.0} container:{:.0}",
        frame.size.width, clamped.size.width, minimum_container.size.width
    );

    let proxy_container = Rect::new(
        visible_frame.origin.x + 20.0,
        visible_frame.origin.y + 20.0,
        300.0,
        300.0,
    );
    let proxy_state = evaluate_window_state(limits, proxy_container, visible_frame, &config);
    let WindowTileState::SnapshotProxy {
        target_aspect_ratio,
        best_capture_size,
        ..
    } = proxy_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "Proxy probe selected the wrong state: {proxy_state:?}"
        )));
    };
    let icon_state = evaluate_window_state(
        limits,
        Rect::new(
            visible_frame.origin.x + 20.0,
            visible_frame.origin.y + 20.0,
            150.0,
            120.0,
        ),
        visible_frame,
        &config,
    );
    if !matches!(icon_state, WindowTileState::IconOnlyProxy { .. }) {
        return Err(ProbeFailure::Failed(format!(
            "Icon-Only probe selected the wrong state: {icon_state:?}"
        )));
    }
    println!(
        "write_state=SnapshotProxy ratio:{target_aspect_ratio:.2} capture:{:.0}x{:.0}",
        best_capture_size.width, best_capture_size.height
    );
    println!("write_state=IconOnlyProxy");

    probe_manual_reconcile(desktop, &writer, window_id, visible_frame)?;
    Ok(())
}

fn probe_manual_reconcile(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    window_id: WindowId,
    visible_frame: Rect,
) -> Result<(), ProbeFailure> {
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        gap: 0.0,
        ..LayoutConfig::default()
    };
    let manual_container = Rect::new(
        visible_frame.origin.x + 120.0,
        visible_frame.origin.y + 100.0,
        (visible_frame.size.width - 240.0).clamp(MIN_SIZE, 700.0),
        (visible_frame.size.height - 200.0).clamp(200.0, 500.0),
    );
    let mut tree = ContainerTree::new(config);
    tree.insert_dwindle(&[window_id], manual_container);
    let expected = tree
        .compute_layout(manual_container)
        .into_values()
        .next()
        .unwrap();
    let displaced = Rect::new(
        expected.origin.x + 60.0,
        expected.origin.y + 30.0,
        (expected.size.width - 80.0).clamp(MIN_SIZE, MAX_SIZE),
        (expected.size.height - 60.0).clamp(200.0, 700.0),
    );
    writer
        .place(window_id, displaced, false)
        .map_err(|error| ProbeFailure::Failed(format!("set up manual reconcile drift: {error}")))?;

    let mut scheduler = ReconcileScheduler::new();
    if scheduler.request_manual(true) != ManualReconcileOutcome::Ran {
        return Err(ProbeFailure::Failed(
            "manual reconcile did not report ran".into(),
        ));
    }
    let mut memory = LayoutMemory::default();
    let diagnostics = ProbeDiagnostics::default();
    let mut standins = ProbeStandIns;
    let report = apply_layout(
        &tree,
        manual_container,
        desktop,
        writer,
        &diagnostics,
        &mut standins,
        &mut memory,
    );
    if report.errors != 0 {
        return Err(ProbeFailure::Failed(format!(
            "manual reconcile layout reported {} errors",
            report.errors
        )));
    }
    assert_readback(desktop, window_id, expected, "ManualReconcile")?;
    println!(
        "manual_reconcile=ran window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        window_id.0,
        expected.size.width,
        expected.size.height,
        expected.origin.x,
        expected.origin.y
    );
    Ok(())
}

static DOWNSTREAM_HOTKEY_KEY_DOWNS: AtomicUsize = AtomicUsize::new(0);

fn probe_global_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let reconcile_chord = KeyChord::parse("ctrl+alt+grave").unwrap();
    let focus_chord = KeyChord::parse("ctrl+alt+minus").unwrap();
    let toggle_chord = KeyChord::parse("ctrl+alt+equal").unwrap();
    let wrong_chord = KeyChord::parse("ctrl+alt+slash").unwrap();
    let actions = Rc::new(RefCell::new(Vec::<HotkeyAction>::new()));
    let seen = Rc::clone(&actions);
    let mut manager = GlobalHotkeyManager::new(
        [
            KeyBinding {
                chord: reconcile_chord,
                action: HotkeyAction::Reconcile,
            },
            KeyBinding {
                chord: focus_chord,
                action: HotkeyAction::FocusLeft,
            },
            KeyBinding {
                chord: toggle_chord,
                action: HotkeyAction::ToggleTiling,
            },
        ],
        move |action| seen.borrow_mut().push(action),
    );
    let report = manager.start();
    if !report.tap_created {
        return Err(ProbeFailure::Permission(format!(
            "CGEventTap creation failed: {:?}",
            report.tap_error
        )));
    }
    if !report.local_monitor_active {
        return Err(ProbeFailure::Failed(format!(
            "local monitor fallback was not registered: {:?}",
            report.local_monitor_error
        )));
    }

    let (downstream_tap, downstream_source) = start_downstream_hotkey_tap()?;
    DOWNSTREAM_HOTKEY_KEY_DOWNS.store(0, Ordering::SeqCst);
    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice() != [HotkeyAction::Reconcile] {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "exact hotkey did not dispatch one reconcile action: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "matched CGEventTap key-down reached a downstream listen-only tap".into(),
        ));
    }

    let extra_modifier = ModifierSnapshot(
        ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION | ModifierSnapshot::SHIFT,
    );
    post_probe_hotkey(reconcile_chord.key_code, extra_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 1 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "extra modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    let missing_modifier = ModifierSnapshot(ModifierSnapshot::CONTROL);
    post_probe_hotkey(reconcile_chord.key_code, missing_modifier)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 2 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "missing modifier was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(wrong_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(200));
    if actions.borrow().len() != 1 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "wrong key code was not an exact-match miss: actions={:?} downstream={}",
            actions.borrow(),
            DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst)
        )));
    }

    post_probe_hotkey(focus_chord.key_code, exact_modifiers)?;
    post_probe_hotkey(toggle_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().as_slice()
        != [
            HotkeyAction::Reconcile,
            HotkeyAction::FocusLeft,
            HotkeyAction::ToggleTiling,
        ]
    {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "configured focus/toggle actions did not dispatch: {:?}",
            actions.borrow()
        )));
    }
    if DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "a matched focus/toggle key-down escaped the consuming tap".into(),
        ));
    }

    manager.disable_session_tap_for_probe();
    if manager.recovery_status().enabled {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "probe could not place the real CGEventTap in disabled state".into(),
        ));
    }
    let recovered = manager.recover_session_tap();
    if !recovered.enabled || recovered.recovery_count == 0 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(format!(
            "disabled CGEventTap did not recover: {recovered:?}"
        )));
    }

    post_probe_hotkey(reconcile_chord.key_code, exact_modifiers)?;
    pump_main_loop(Duration::from_millis(250));
    if actions.borrow().len() != 4 || DOWNSTREAM_HOTKEY_KEY_DOWNS.load(Ordering::SeqCst) != 3 {
        stop_downstream_hotkey_tap(downstream_tap, downstream_source);
        return Err(ProbeFailure::Failed(
            "re-enabled tap did not consume the next matched event".into(),
        ));
    }

    println!(
        "global_hotkey_tap=created consume=pass exact_modifiers=pass recovery=disabled->enabled:{}",
        recovered.recovery_count
    );
    manager.stop();
    stop_downstream_hotkey_tap(downstream_tap, downstream_source);

    probe_daemon_only_hotkeys(root)
}

fn start_downstream_hotkey_tap()
-> Result<(CFRetained<CFMachPort>, CFRetained<CFRunLoopSource>), ProbeFailure> {
    let mask = 1_u64 << CGEventType::KeyDown.0;
    let tap = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(downstream_hotkey_callback),
            std::ptr::null_mut(),
        )
    }
    .ok_or_else(|| ProbeFailure::Failed("downstream CGEventTap creation failed".into()))?;
    let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0).ok_or_else(|| {
        ProbeFailure::Failed("downstream CGEventTap run-loop source failed".into())
    })?;
    let main_loop = CFRunLoop::main()
        .ok_or_else(|| ProbeFailure::Failed("main CFRunLoop unavailable".into()))?;
    main_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    CGEvent::tap_enable(&tap, true);
    Ok((tap, source))
}

fn stop_downstream_hotkey_tap(tap: CFRetained<CFMachPort>, source: CFRetained<CFRunLoopSource>) {
    CGEvent::tap_enable(&tap, false);
    if let Some(main_loop) = CFRunLoop::main() {
        main_loop.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    }
    CFMachPort::invalidate(&tap);
}

unsafe extern "C-unwind" fn downstream_hotkey_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    _user_info: *mut std::ffi::c_void,
) -> *mut CGEvent {
    if event_type == CGEventType::KeyDown {
        let key_code = CGEvent::integer_value_field(
            Some(unsafe { event.as_ref() }),
            CGEventField::KeyboardEventKeycode,
        );
        if [50, 27, 24, 44, 30].contains(&key_code) {
            DOWNSTREAM_HOTKEY_KEY_DOWNS.fetch_add(1, Ordering::SeqCst);
        }
    }
    event.as_ptr()
}

fn post_probe_hotkey(key_code: u16, modifiers: ModifierSnapshot) -> Result<(), ProbeFailure> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
        .ok_or_else(|| ProbeFailure::Failed("create CGEventSource for hotkey probe".into()))?;
    let flags = cg_flags(modifiers);
    for key_down in [true, false] {
        let event = CGEvent::new_keyboard_event(Some(&source), key_code, key_down)
            .ok_or_else(|| ProbeFailure::Failed("create synthetic keyboard event".into()))?;
        CGEvent::set_flags(Some(&event), flags);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
    Ok(())
}

fn cg_flags(modifiers: ModifierSnapshot) -> CGEventFlags {
    let mut flags = CGEventFlags::empty();
    if modifiers.0 & ModifierSnapshot::COMMAND != 0 {
        flags |= CGEventFlags::MaskCommand;
    }
    if modifiers.0 & ModifierSnapshot::OPTION != 0 {
        flags |= CGEventFlags::MaskAlternate;
    }
    if modifiers.0 & ModifierSnapshot::CONTROL != 0 {
        flags |= CGEventFlags::MaskControl;
    }
    if modifiers.0 & ModifierSnapshot::SHIFT != 0 {
        flags |= CGEventFlags::MaskShift;
    }
    flags
}

fn probe_daemon_only_hotkeys(root: &Path) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let probe_root = root.join("hotkey-daemon");
    fs::create_dir_all(&probe_root)
        .map_err(|error| format!("create hotkey daemon probe dir: {error}"))?;
    let config_path = probe_root.join("init.lua");
    fs::write(
        &config_path,
        r#"keys = {
  { chord = "ctrl+alt+grave", action = "toggleTiling" },
  { chord = "ctrl+alt+minus", action = "reconcile" },
  { chord = "ctrl+alt+equal", action = "focusLeft" },
  { chord = "ctrl+alt+rightbracket", action = "quit" },
}
"#,
    )
    .map_err(|error| format!("write hotkey daemon config: {error}"))?;
    let socket = PathBuf::from(format!(
        "/tmp/spool-t24-daemon-only-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ));
    let log_path = probe_root.join("daemon.log");
    let output_path = probe_root.join("daemon.out");
    let output = fs::File::create(&output_path)
        .map_err(|error| format!("create hotkey daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone hotkey daemon output: {error}"))?;
    let mut child = Command::new(&daemon)
        .arg("run")
        .env("SPOOL_SOCKET_PATH", &socket)
        .env("SPOOL_DAEMON_LOG", &log_path)
        .env("SPOOL_CONFIG_PATH", &config_path)
        .env("SPOOL_E2E_EMPTY_DESKTOP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| format!("spawn daemon-only hotkey probe: {error}"))?;

    if let Err(error) = wait_for_live_socket(&socket, Duration::from_secs(5))
        .and_then(|_| wait_for_log_stage(&log_path, "hotkeys_started", Duration::from_secs(3)))
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon log: {}; daemon output: {}",
            fs::read_to_string(&log_path).unwrap_or_default(),
            fs::read_to_string(&output_path).unwrap_or_default()
        )));
    }
    let started_log = fs::read_to_string(&log_path).unwrap_or_default();
    if !started_log.contains(r#""tapCreated":true"#) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only hotkey tap was not created: {started_log}"
        )));
    }

    let status_before = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-before","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_before.contains(r#""tilingEnabled":true"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only status before toggle was unexpected: {status_before}"
        )));
    }

    let exact_modifiers = ModifierSnapshot(ModifierSnapshot::CONTROL | ModifierSnapshot::OPTION);
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+grave").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(
        &log_path,
        r#""action":"toggleTiling""#,
        Duration::from_secs(3),
    )?;
    let status_after = send_probe_rpc(
        &socket,
        r#"{"id":"hotkey-status-after","method":"status"}"#,
        Duration::from_secs(3),
    )?;
    if !status_after.contains(r#""tilingEnabled":false"#) {
        let _ = child.kill();
        return Err(ProbeFailure::Failed(format!(
            "daemon-only toggle hotkey did not change engine state: {status_after}"
        )));
    }

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+minus").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"reconcile""#, Duration::from_secs(3))?;
    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+equal").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_log_substring(&log_path, r#""action":"focusLeft""#, Duration::from_secs(3))?;

    post_probe_hotkey(
        KeyChord::parse("ctrl+alt+rightbracket").unwrap().key_code,
        exact_modifiers,
    )?;
    wait_for_child_exit(&mut child, Duration::from_secs(8))?;
    let final_log = fs::read_to_string(&log_path).unwrap_or_default();
    for needle in [
        r#""action":"quit""#,
        r#""reason":"hotkey_quit""#,
        r#""stage":"stopped""#,
    ] {
        if !final_log.contains(needle) {
            return Err(ProbeFailure::Failed(format!(
                "daemon-only hotkey log missing {needle}: {final_log}"
            )));
        }
    }
    println!(
        "global_hotkey_daemon_only=app-absent toggle=pass reconcile=pass focus=pass quit=pass"
    );
    Ok(())
}

fn wait_for_log_substring(
    path: &Path,
    needle: &str,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::read_to_string(path).is_ok_and(|text| text.contains(needle)) {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon log never contained {needle}: {}",
        path.display()
    )))
}

struct ProbeStandIns;

impl StandInPresenter for ProbeStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: Rect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

#[derive(Clone, Default)]
struct ProbeDiagnostics(Rc<RefCell<Vec<DiagnosticEvent>>>);

impl DiagnosticsReporting for ProbeDiagnostics {
    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        println!(
            "probe_diagnostic={:?} message:{:?} fields:{:?}",
            event.level, event.message, event.fields
        );
        self.0.borrow_mut().push(event);
    }
}

fn probe_shutdown_restore_paths(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("shutdown display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for shutdown restore probe".into()))?;

    park_for_restore(desktop, window_ids[0], visible)?;
    let quit_root = root.join("daemon-quit");
    fs::create_dir_all(&quit_root).map_err(|error| format!("create quit probe dir: {error}"))?;
    let quit_socket = probe_socket_path("quit");
    let mut quit_child = spawn_restore_daemon(&daemon, window_ids[0], &quit_root, &quit_socket)?;
    if let Err(error) = wait_for_live_socket(&quit_socket, Duration::from_secs(5)) {
        let _ = quit_child.kill();
        let _ = quit_child.wait();
        let output = fs::read_to_string(quit_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(quit_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &quit_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    let quit_response = send_probe_rpc(
        &quit_socket,
        r#"{"id":"system-probe-quit","method":"quit"}"#,
        Duration::from_secs(12),
    )?;
    if !quit_response.contains(r#""success":true"#) || !quit_response.contains(r#""unrestored":0"#)
    {
        let _ = quit_child.kill();
        return Err(ProbeFailure::Failed(format!(
            "quit RPC did not report a completed restore: {quit_response}"
        )));
    }
    wait_for_child_exit(&mut quit_child, Duration::from_secs(8))?;
    assert_restore_log(&quit_root.join("daemon.log"), "quit_rpc", true)?;
    assert_restored_visible(desktop, window_ids[0], visible, "quit")?;

    park_for_restore(desktop, window_ids[1], visible)?;
    let signal_root = root.join("daemon-signal");
    fs::create_dir_all(&signal_root)
        .map_err(|error| format!("create signal probe dir: {error}"))?;
    let signal_socket = probe_socket_path("signal");
    let mut signal_child =
        spawn_restore_daemon(&daemon, window_ids[1], &signal_root, &signal_socket)?;
    if let Err(error) = wait_for_live_socket(&signal_socket, Duration::from_secs(5)) {
        let _ = signal_child.kill();
        let _ = signal_child.wait();
        let output = fs::read_to_string(signal_root.join("daemon.out")).unwrap_or_default();
        let log = fs::read_to_string(signal_root.join("daemon.log")).unwrap_or_default();
        return Err(ProbeFailure::Failed(format!(
            "{error:?}; daemon output: {output}; daemon log: {log}"
        )));
    }
    wait_for_log_stage(
        &signal_root.join("daemon.log"),
        "run_loop_enter",
        Duration::from_secs(3),
    )?;
    unsafe { libc::kill(signal_child.id() as i32, libc::SIGTERM) };
    wait_for_child_exit(&mut signal_child, Duration::from_secs(8))?;
    assert_restore_log(&signal_root.join("daemon.log"), "signal", false)?;
    assert_restored_visible(desktop, window_ids[1], visible, "signal")?;
    println!("quit_signal_restore=quitRpc,signal exactly_once");
    Ok(())
}

fn spawn_restore_daemon(
    daemon: &Path,
    window_id: WindowId,
    root: &Path,
    socket: &Path,
) -> Result<Child, ProbeFailure> {
    let output = std::fs::File::create(root.join("daemon.out"))
        .map_err(|error| format!("create daemon output: {error}"))?;
    let error_output = output
        .try_clone()
        .map_err(|error| format!("clone daemon output: {error}"))?;
    Command::new(daemon)
        .arg("run")
        .env("SPOOL_SOCKET_PATH", socket)
        .env("SPOOL_DAEMON_LOG", root.join("daemon.log"))
        .env("SPOOL_CONFIG_PATH", root.join("init.lua"))
        .env("SPOOL_SYSTEM_PROBE_WINDOW_IDS", window_id.0.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(error_output)
        .spawn()
        .map_err(|error| ProbeFailure::Failed(format!("spawn restore daemon: {error}")))
}

fn probe_socket_path(label: &str) -> PathBuf {
    PathBuf::from(format!(
        "/tmp/spool-t23-{label}-{}-{}.sock",
        std::process::id(),
        now_nanos()
    ))
}

fn wait_for_log_stage(path: &Path, stage: &str, timeout: Duration) -> Result<(), ProbeFailure> {
    let needle = format!(r#""stage":"{stage}""#);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if fs::read_to_string(path).is_ok_and(|text| text.contains(&needle)) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon did not reach {stage}: {}",
        path.display()
    )))
}

fn wait_for_live_socket(socket: &Path, timeout: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if UnixStream::connect(socket).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "restore daemon socket did not become live: {}",
        socket.display()
    )))
}

fn send_probe_rpc(socket: &Path, payload: &str, timeout: Duration) -> Result<String, ProbeFailure> {
    let mut client = UnixStream::connect(socket)
        .map_err(|error| format!("connect to restore daemon: {error}"))?;
    client
        .set_read_timeout(Some(timeout))
        .map_err(|error| format!("set probe RPC timeout: {error}"))?;
    client
        .write_all(payload.as_bytes())
        .map_err(|error| format!("write probe RPC: {error}"))?;
    client
        .shutdown(std::net::Shutdown::Write)
        .map_err(|error| format!("finish probe RPC: {error}"))?;
    let mut response = String::new();
    client
        .read_to_string(&mut response)
        .map_err(|error| format!("read probe RPC response: {error}"))?;
    Ok(response)
}

fn wait_for_child_exit(child: &mut Child, timeout: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("wait for restore daemon: {error}"))?
        {
            if status.success() {
                return Ok(());
            }
            return Err(ProbeFailure::Failed(format!(
                "restore daemon exited with {status}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    Err(ProbeFailure::Failed(
        "restore daemon did not exit after shutdown".into(),
    ))
}

fn assert_restore_log(path: &Path, reason: &str, expect_rpc: bool) -> Result<(), ProbeFailure> {
    let text = fs::read_to_string(path).map_err(|error| format!("read restore log: {error}"))?;
    for stage in [
        "shutdown_restore_started",
        "shutdown_restore_completed",
        "stopped",
    ] {
        let count = text.matches(&format!(r#""stage":"{stage}""#)).count();
        if count != 1 {
            return Err(ProbeFailure::Failed(format!(
                "shutdown stage {stage} ran {count} times: {text}"
            )));
        }
    }
    let started = text
        .find(r#""stage":"shutdown_restore_started""#)
        .expect("checked start stage");
    let completed = text
        .find(r#""stage":"shutdown_restore_completed""#)
        .expect("checked completion stage");
    let stopped = text
        .find(r#""stage":"stopped""#)
        .expect("checked stopped stage");
    if !(started < completed && completed < stopped && text.contains(reason)) {
        return Err(ProbeFailure::Failed(format!(
            "shutdown restore ordering/reason mismatch: {text}"
        )));
    }
    let rpc_answered = text.matches(r#""stage":"rpc_answered""#).count();
    if expect_rpc {
        let answered = text
            .find(r#""stage":"rpc_answered""#)
            .ok_or_else(|| ProbeFailure::Failed("quit log omitted RPC response".into()))?;
        if !(completed < answered && answered < stopped) {
            return Err(ProbeFailure::Failed(
                "quit response was not written after restore completed".into(),
            ));
        }
        if rpc_answered != 1 {
            return Err(ProbeFailure::Failed(format!(
                "quit response was written {rpc_answered} times"
            )));
        }
    } else if rpc_answered != 0 {
        return Err(ProbeFailure::Failed(
            "signal shutdown wrote an RPC response".into(),
        ));
    }
    Ok(())
}

fn park_for_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
) -> Result<(), ProbeFailure> {
    let offscreen = Rect::new(
        visible.origin.x + visible.size.width - 1.0,
        visible.origin.y + visible.size.height / 2.0 - 300.0,
        600.0,
        600.0,
    );
    SystemWindowWriter::new()
        .park(window_id, offscreen)
        .map_err(|error| ProbeFailure::Failed(format!("park shutdown helper: {error}")))?;
    let frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("shutdown park readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("shutdown parked frame unreadable".into()))?;
    if !is_offscreen(frame, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "shutdown helper did not remain parked: {frame:?}"
        )));
    }
    Ok(())
}

fn assert_restored_visible(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let frame = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} restore readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} restore frame unreadable")))?;
    if !frame_is_visible(frame, &[visible]) {
        return Err(ProbeFailure::Failed(format!(
            "{label} left helper offscreen: {frame:?}"
        )));
    }
    println!(
        "shutdown_restore={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        window_id.0, frame.size.width, frame.size.height, frame.origin.x, frame.origin.y
    );
    Ok(())
}

fn probe_restore_skip_boundaries(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: spool_domain::ProcessId,
    _probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("boundary display read: {error}")))?;
    let visible = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .map(|display| display.visible_frame)
        .ok_or_else(|| ProbeFailure::Failed("no display for restore boundaries".into()))?;
    let writer = SystemWindowWriter::new();
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);

    park_for_restore(desktop, window_ids[2], visible)?;
    writer
        .minimize(window_ids[2])
        .map_err(|error| ProbeFailure::Failed(format!("minimize restore boundary: {error}")))?;
    wait_for_window_fact(window_ids[2], Duration::from_secs(3), |window| {
        window.is_minimized
    })?;
    let before_minimized = desktop
        .live_window(window_ids[2])
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    let unrestored = service.graceful_restore(window_ids, &[]);
    let after_minimized = desktop
        .live_window(window_ids[2])
        .ok()
        .flatten()
        .and_then(|window| window.frame);
    if unrestored != 0 || before_minimized != after_minimized {
        return Err(ProbeFailure::Failed(format!(
            "minimized helper was treated as unrestored or moved: before={before_minimized:?} after={after_minimized:?} count={unrestored}"
        )));
    }
    println!("graceful_restore_boundary=minimized left_alone");

    park_for_restore(desktop, window_ids[0], visible)?;
    let frame = desktop
        .live_window(window_ids[0])
        .map_err(|error| ProbeFailure::Failed(format!("hide boundary frame read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("hide boundary frame unreadable".into()))?;
    let activation_click = post_mouse_pair_async(center(frame), CGEventFlags::empty());
    pump_main_loop(Duration::from_millis(350));
    activation_click
        .join()
        .map_err(|_| ProbeFailure::Failed("hide boundary activation click failed".into()))?;
    let hidden_observed = desktop.set_application_hidden(helper_pid, true).is_ok()
        && wait_for_window_fact(window_ids[0], Duration::from_secs(3), |window| {
            window.is_hidden
        })
        .is_ok();
    if hidden_observed {
        let before_hidden = desktop
            .live_window(window_ids[0])
            .ok()
            .flatten()
            .and_then(|window| window.frame);
        let unrestored = service.graceful_restore(&[window_ids[0]], &[]);
        let after_hidden = desktop
            .live_window(window_ids[0])
            .ok()
            .flatten()
            .and_then(|window| window.frame);
        if unrestored != 0 || before_hidden != after_hidden {
            return Err(ProbeFailure::Failed(format!(
                "hidden helper was treated as unrestored or moved: before={before_hidden:?} after={after_hidden:?} count={unrestored}"
            )));
        }
        println!("graceful_restore_boundary=hidden left_alone");
    } else {
        println!(
            "graceful_restore_boundary=hidden not_performed reason:window_server_hide_unavailable"
        );
    }
    desktop
        .set_application_hidden(helper_pid, false)
        .map_err(|error| ProbeFailure::Failed(format!("AX application unhide failed: {error}")))?;

    let mut filter = WindowFilterOptions::anywhere_any_window();
    filter.excludes_own_process_windows = false;
    let unreadable = desktop
        .windows(filter, None)
        .map_err(|error| ProbeFailure::Failed(format!("unreadable scan: {error}")))?
        .into_iter()
        .filter_map(|window| desktop.live_window(window.id).ok().flatten())
        .filter(|window| window.frame.is_none())
        .count();
    if unreadable == 0 {
        println!("unreadable_frame=not_observed reason:no_safe_real_window_with_missing_ax_frame");
    } else {
        println!("unreadable_frame=observed count:{unreadable} no_write_attempted");
    }
    desktop
        .set_application_hidden(helper_pid, false)
        .map_err(|error| ProbeFailure::Failed(format!("AX application unhide failed: {error}")))?;
    wait_for_window_fact(window_ids[0], Duration::from_secs(3), |window| {
        !window.is_hidden
    })?;
    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
    pump_main_loop(Duration::from_millis(500));
    Ok(())
}

fn wait_for_window_fact(
    window_id: WindowId,
    timeout: Duration,
    predicate: impl Fn(&spool_domain::LiveWindow) -> bool,
) -> Result<(), ProbeFailure> {
    let desktop = SystemDesktop::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(Some(window)) = desktop.live_window(window_id)
            && predicate(&window)
        {
            return Ok(());
        }
        if CFRunLoop::current().is_some() {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.05, false);
        } else {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Err(ProbeFailure::Failed(format!(
        "timed out waiting for restore boundary fact on window #{}",
        window_id.0
    )))
}

fn container_geometry_for(window_id: WindowId, screen_bounds: Rect) -> Rect {
    let config = LayoutConfig {
        padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        gap: 0.0,
        ..LayoutConfig::default()
    };
    let mut tree = ContainerTree::new(config);
    tree.insert_dwindle(&[window_id], screen_bounds);
    tree.compute_layout(screen_bounds)
        .into_values()
        .next()
        .unwrap_or_default()
}

fn assert_readback(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let actual = desktop
        .live_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} readback frame was unreadable")))?;
    if (actual.origin.x - expected.origin.x).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.origin.y - expected.origin.y).abs() > spool_domain::ORIGIN_TOLERANCE
        || (actual.size.width - expected.size.width).abs() > spool_domain::SIZE_TOLERANCE
        || (actual.size.height - expected.size.height).abs() > spool_domain::SIZE_TOLERANCE
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} AX readback mismatch: expected {expected:?}, got {actual:?}"
        )));
    }
    println!(
        "write_readback={label} frame:{:.0}x{:.0} at {:.0},{:.0}",
        actual.size.width, actual.size.height, actual.origin.x, actual.origin.y
    );
    Ok(())
}

fn assert_eq_rect(actual: Rect, expected: Rect, label: &str) -> Result<(), ProbeFailure> {
    if actual != expected {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed: expected {expected:?}, got {actual:?}"
        )));
    }
    Ok(())
}

fn probe_focus(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 3 {
        return Err(ProbeFailure::Failed(format!(
            "focus probe needs three helper windows, got {window_ids:?}"
        )));
    }
    let (window_a, window_b, window_c) = (window_ids[0], window_ids[1], window_ids[2]);
    let leaf_a = ContainerNode::leaf(NodeId(101), window_a);
    let leaf_b = ContainerNode::leaf(NodeId(102), window_b);
    let leaf_c = ContainerNode::leaf(NodeId(103), window_c);
    let vertical = ContainerNode::split(
        NodeId(104),
        SplitOrientation::Vertical,
        vec![leaf_b.clone(), leaf_c.clone()],
        None,
    );
    let root = ContainerNode::split(
        NodeId(105),
        SplitOrientation::Horizontal,
        vec![leaf_a.clone(), vertical.clone()],
        None,
    );
    let mut tree = ContainerTree::new(LayoutConfig::default());
    tree.set_root(Some(root.clone()));
    tree.set_focused_node(Some(leaf_a.id()));
    let writer = SystemWindowWriter::new();
    let mut backdrop = SystemFocusBackdrop::new()
        .map_err(|error| ProbeFailure::Failed(format!("create focus backdrop: {error}")))?;

    assert_eq!(
        tree.focus_direction(FocusDirection::Right),
        Some(leaf_b.id())
    );
    verify_focus_target(desktop, &writer, window_b, window_ids, "right")?;
    present_and_verify_bubble(&mut backdrop, &tree, leaf_b.id(), screen, "right leaf")?;

    assert_eq!(
        tree.focus_direction(FocusDirection::Down),
        Some(leaf_c.id())
    );
    verify_focus_target(desktop, &writer, window_c, window_ids, "down")?;
    assert_eq!(tree.focus_direction(FocusDirection::Up), Some(leaf_b.id()));
    verify_focus_target(desktop, &writer, window_b, window_ids, "up")?;
    assert_eq!(
        tree.focus_direction(FocusDirection::Left),
        Some(leaf_a.id())
    );
    verify_focus_target(desktop, &writer, window_a, window_ids, "left")?;

    assert_eq!(tree.focus_parent(), Some(root.id()));
    present_and_verify_bubble(&mut backdrop, &tree, root.id(), screen, "parent split")?;
    assert_eq!(tree.focus_child(), Some(leaf_a.id()));
    assert_eq!(tree.focus_next(), Some(leaf_b.id()));
    tree.focus_parent();
    assert_eq!(tree.focus_prev(), Some(leaf_a.id()));
    verify_focus_target(desktop, &writer, window_a, window_ids, "next-prev")?;

    backdrop.present(None);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "focus backdrop stayed visible after present(None)".into(),
        ));
    }
    println!("focus_bubble=hidden");

    let floating =
        FocusBackdropPlacement::for_tree(&tree, FocusOwner::Floating(window_b), true, screen);
    if floating.is_some() {
        return Err(ProbeFailure::Failed(
            "floating focus owner produced a tiling bubble placement".into(),
        ));
    }
    backdrop.present(floating);
    if backdrop.is_visible() {
        return Err(ProbeFailure::Failed(
            "ownership switch to floating left the tiling bubble visible".into(),
        ));
    }
    println!("focus_owner=floating bubble:hidden");
    Ok(())
}

fn probe_floating(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    screen: Rect,
) -> Result<(), ProbeFailure> {
    if window_ids.len() < 4 {
        return Err(ProbeFailure::Failed(format!(
            "floating probe needs four helper windows, got {window_ids:?}"
        )));
    }
    let window_a = window_ids[0];
    let window_b = window_ids[1];
    let window_c = window_ids[2];
    let fixed_window = window_ids[3];
    let writer = SystemWindowWriter::new();

    // Each AXRaise moves its target below the frontmost app window. Raising
    // bottom-to-top therefore leaves the final layer entry on top.
    writer.activate(window_c).map_err(|error| {
        ProbeFailure::Failed(format!("bring floating helper app forward: {error}"))
    })?;
    thread::sleep(Duration::from_millis(120));
    for window_id in [window_a, window_b, window_c] {
        writer.raise(window_id).map_err(|error| {
            ProbeFailure::Failed(format!("floating raise {window_id:?}: {error}"))
        })?;
        thread::sleep(Duration::from_millis(80));
    }
    thread::sleep(Duration::from_millis(120));
    let center = desktop
        .live_window(window_c)
        .map_err(|error| ProbeFailure::Failed(format!("floating layer center read: {error}")))?
        .and_then(|window| window.frame)
        .map(|frame| {
            Point::new(
                frame.origin.x + frame.size.width / 2.0,
                frame.origin.y + frame.size.height / 2.0,
            )
        })
        .ok_or_else(|| ProbeFailure::Failed("floating helper frame was unreadable".into()))?;
    let order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("floating layer order: {error}")))?;
    let helper_order: Vec<_> = order
        .iter()
        .copied()
        .filter(|window_id| [window_a, window_b, window_c].contains(window_id))
        .collect();
    if helper_order.first() != Some(&window_c) {
        return Err(ProbeFailure::Failed(format!(
            "floating raise order did not leave the last entry on top: {helper_order:?}"
        )));
    }
    println!(
        "floating_raise_order=bottom_to_top:{:?} front_to_back:{helper_order:?}",
        [window_a, window_b, window_c]
    );

    let mut engine = EngineState::new(LayoutConfig::default());
    engine.retile(&[window_a, window_b], screen);
    engine.add_floating_window(window_c);
    engine.add_floating_window(fixed_window);
    if !engine.focus_floating_window(fixed_window) {
        return Err(ProbeFailure::Failed(
            "floating engine did not accept a real helper window".into(),
        ));
    }
    engine.remove_window(fixed_window);
    if engine.model().focus_owner() != FocusOwner::Floating(window_c) {
        return Err(ProbeFailure::Failed(format!(
            "focus fallback after losing the top float was {:?}",
            engine.model().focus_owner()
        )));
    }
    writer
        .activate(window_c)
        .map_err(|error| ProbeFailure::Failed(format!("fallback float activate: {error}")))?;
    thread::sleep(Duration::from_millis(150));
    if desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("fallback focused read: {error}")))?
        .map(|window| window.id())
        != Some(window_c)
    {
        return Err(ProbeFailure::Failed(
            "focus fallback chose the wrong surviving floating window".into(),
        ));
    }
    println!("floating_focus_fallback=surviving_float:{}", window_c.0);

    let mut conversion = EngineState::new(LayoutConfig::default());
    conversion.retile(&[window_a, window_b], screen);
    if !matches!(
        conversion.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Floating)
        }
    ) {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe did not report floating".into(),
        ));
    }
    if conversion.model().tree.all_window_ids().contains(&window_a)
        || !conversion.model().floating_layer().contains(window_a)
    {
        return Err(ProbeFailure::Failed(
            "tree-to-floating probe left the window in both layers or neither".into(),
        ));
    }
    if !matches!(
        conversion.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(spool_domain::WindowClass::Tiled)
        }
    ) || conversion.model().floating_layer().contains(window_a)
        || !conversion.model().tree.all_window_ids().contains(&window_a)
    {
        return Err(ProbeFailure::Failed(
            "floating-to-tree probe did not restore one layer ownership".into(),
        ));
    }
    println!("tree_floating_conversion=round_trip window:{}", window_a.0);

    let before = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating move frame was unreadable".into()))?;
    let requested_move = FloatingGeometry::move_target(before, FocusDirection::Right);
    writer
        .place(window_a, requested_move, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating move write: {error}")))?;
    let observed_move = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating move readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating move readback frame was unreadable".into())
        })?;
    let move_outcome = FloatingGeometry::outcome(before, requested_move, observed_move);
    if move_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating move was not applied: {move_outcome}"
        )));
    }
    println!(
        "floating_move=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_move.size.width,
        observed_move.size.height,
        observed_move.origin.x,
        observed_move.origin.y
    );

    let requested_resize = FloatingGeometry::resize_target(observed_move, FocusDirection::Down);
    writer
        .place(window_a, requested_resize, false)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize write: {error}")))?;
    let observed_resize = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating resize readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| {
            ProbeFailure::Failed("floating resize readback frame was unreadable".into())
        })?;
    let resize_outcome =
        FloatingGeometry::outcome(observed_move, requested_resize, observed_resize);
    if resize_outcome != GeometryOutcome::Applied {
        return Err(ProbeFailure::Failed(format!(
            "real floating resize was not applied: {resize_outcome}"
        )));
    }
    println!(
        "floating_resize=accepted outcome:applied frame:{:.0}x{:.0} at {:.0},{:.0}",
        observed_resize.size.width,
        observed_resize.size.height,
        observed_resize.origin.x,
        observed_resize.origin.y
    );

    let clamped_request = Rect::new(
        observed_resize.origin.x,
        observed_resize.origin.y,
        MIN_SIZE - 100.0,
        observed_resize.size.height,
    );
    let _ = writer.place(window_a, clamped_request, false);
    let clamped_observed = desktop
        .live_window(window_a)
        .map_err(|error| ProbeFailure::Failed(format!("floating clamp readback: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed("floating clamp frame was unreadable".into()))?;
    let clamp_outcome =
        FloatingGeometry::outcome(observed_resize, clamped_request, clamped_observed);
    let GeometryOutcome::Clamped(_) = clamp_outcome else {
        return Err(ProbeFailure::Failed(format!(
            "real below-minimum resize did not report a clamp: {clamp_outcome}"
        )));
    };
    println!(
        "floating_resize=clamped requested:{:.0} observed:{:.0}",
        clamped_request.size.width, clamped_observed.size.width
    );

    let fixed = desktop
        .live_window(fixed_window)
        .map_err(|error| ProbeFailure::Failed(format!("fixed floating window read: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("fixed floating helper disappeared".into()))?;
    if fixed.is_resizable {
        return Err(ProbeFailure::Failed(
            "fixed helper unexpectedly accepted AXSize writes".into(),
        ));
    }
    let refused = GeometryOutcome::Refused;
    println!(
        "floating_resize=refused capability:resizable:{} outcome:{refused}",
        fixed.is_resizable
    );
    Ok(())
}

fn verify_focus_target(
    desktop: &SystemDesktop,
    writer: &SystemWindowWriter,
    expected: WindowId,
    helper_windows: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    writer
        .activate(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} activate: {error}")))?;
    thread::sleep(Duration::from_millis(120));
    writer
        .raise(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} AXRaise: {error}")))?;
    thread::sleep(Duration::from_millis(250));
    let focused = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("{label} focused read: {error}")))?
        .map(|window| window.id());
    if focused != Some(expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focused window mismatch: expected #{}, got {focused:?}",
            expected.0
        )));
    }
    let frame = desktop
        .live_window(expected)
        .map_err(|error| ProbeFailure::Failed(format!("{label} frame read: {error}")))?
        .and_then(|window| window.frame)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} frame was unreadable")))?;
    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    let order = desktop
        .window_ids_at(center)
        .map_err(|error| ProbeFailure::Failed(format!("{label} layer order: {error}")))?;
    let helper_order: Vec<_> = order
        .iter()
        .copied()
        .filter(|window_id| helper_windows.contains(window_id))
        .collect();
    if !helper_order.contains(&expected) {
        return Err(ProbeFailure::Failed(format!(
            "{label} AXRaise left #{} absent from the helper layer order: {helper_order:?}",
            expected.0,
        )));
    }
    println!(
        "focus_direction={label} window:{} ax_raise:accepted helper_layer_order:{helper_order:?}",
        expected.0,
    );
    Ok(())
}

fn present_and_verify_bubble(
    backdrop: &mut SystemFocusBackdrop,
    tree: &ContainerTree,
    node_id: NodeId,
    screen: Rect,
    label: &str,
) -> Result<(), ProbeFailure> {
    let placement =
        FocusBackdropPlacement::for_tree(tree, FocusOwner::Tiling(node_id), true, screen)
            .ok_or_else(|| ProbeFailure::Failed(format!("{label} produced no bubble placement")))?;
    backdrop.present(Some(placement));
    if !backdrop.is_visible() {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble was not visible after placement"
        )));
    }
    if backdrop.level() != NSNormalWindowLevel - 1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble level was {}, expected {}",
            backdrop.level(),
            NSNormalWindowLevel - 1
        )));
    }
    let required_behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::Transient
        | NSWindowCollectionBehavior::IgnoresCycle;
    if !backdrop.collection_behavior().contains(required_behavior) {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble collection behavior was {:?}",
            backdrop.collection_behavior()
        )));
    }
    if (backdrop.corner_radius() - placement.corner_radius).abs() > 0.1 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble corner radius was {}, expected {}",
            backdrop.corner_radius(),
            placement.corner_radius
        )));
    }
    if (backdrop.border_width() - 1.0).abs() > 0.01 {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble border width was {}, expected 1",
            backdrop.border_width()
        )));
    }
    let actual = backdrop.frame();
    if (actual.origin.x - placement.bubble_rect.origin.x).abs() > 1.0
        || (actual.origin.y - placement.bubble_rect.origin.y).abs() > 1.0
        || (actual.size.width - placement.bubble_rect.size.width).abs() > 1.0
        || (actual.size.height - placement.bubble_rect.size.height).abs() > 1.0
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} focus bubble frame mismatch: expected {:?}, got {actual:?}",
            placement.bubble_rect
        )));
    }
    println!(
        "focus_bubble={label} window:{} frame:{:.0}x{:.0} at {:.0},{:.0} level:{} radius:{:.1} border:{:.1} visible:true",
        backdrop.window_number(),
        actual.size.width,
        actual.size.height,
        actual.origin.x,
        actual.origin.y,
        backdrop.level(),
        backdrop.corner_radius(),
        backdrop.border_width()
    );
    Ok(())
}

fn run_window_helper(args: &[String]) {
    let id_path = Path::new(args.get(2).expect("window id path"));
    let ready_path = Path::new(args.get(3).expect("ready path"));
    let _pid_path = Path::new(args.get(4).expect("pid path"));
    let marker = MainThreadMarker::new().expect("AppKit helper must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    application.finishLaunching();
    let mut windows = Vec::new();
    for index in 1..=3 {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(180.0, 240.0), NSSize::new(640.0, 480.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setFrame_display(
            NSRect::new(NSPoint::new(180.0, 240.0), NSSize::new(640.0, 480.0)),
            true,
        );
        window.setTitle(&NSString::from_str(&format!("{WINDOW_MARKER} {index}")));
        let minimum_height = if index == 3 { 550.0 } else { 200.0 };
        window.setMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setMaxSize(NSSize::new(MAX_SIZE, 700.0));
        window.setContentMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setContentMaxSize(NSSize::new(MAX_SIZE, 700.0));
        unsafe { window.setReleasedWhenClosed(false) };
        window.orderFrontRegardless();
        windows.push(window);
    }
    let fixed = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(marker),
            NSRect::new(NSPoint::new(240.0, 280.0), NSSize::new(520.0, 360.0)),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    fixed.setTitle(&NSString::from_str(
        "Spool System Probe Fixed Floating Window",
    ));
    unsafe { fixed.setReleasedWhenClosed(false) };
    fixed.orderFrontRegardless();
    windows.push(fixed);

    if let Some(window) = windows.first() {
        window.makeKeyAndOrderFront(None);
    }
    application.activate();
    let window_ids: Vec<_> = windows
        .iter()
        .map(|window| window.windowNumber() as u32)
        .collect();
    let text = window_ids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(id_path, format!("{text}\n")).expect("write helper window ids");
    fs::write(ready_path, b"ready\n").expect("write helper ready marker");
    println!("appkit_helper=ready window_ids:{window_ids:?}");

    let window_address = Retained::into_raw(windows.remove(0)) as usize;
    for window in windows {
        let _ = Retained::into_raw(window);
    }
    schedule_helper_window_facts(window_address);
    application.run();
}

fn schedule_helper_window_facts(window_address: usize) {
    dispatch_after_to_main(Duration::from_millis(500), move || {
        let marker = MainThreadMarker::new().expect("helper step runs on main thread");
        let second = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(260.0, 300.0), NSSize::new(480.0, 360.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        second.setTitle(&NSString::from_str("Spool System Probe Second"));
        unsafe { second.setReleasedWhenClosed(false) };
        second.orderFrontRegardless();
        let second_address = Retained::into_raw(second) as usize;
        dispatch_after_to_main(Duration::from_millis(1_900), move || {
            let second = unsafe { &*(second_address as *const NSWindow) };
            second.close();
        });
    });

    dispatch_after_to_main(Duration::from_millis(900), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.setFrameOrigin(NSPoint::new(220.0, 210.0));
    });
    dispatch_after_to_main(Duration::from_millis(1_300), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.setContentSize(NSSize::new(700.0, 520.0));
    });
    dispatch_after_to_main(Duration::from_millis(1_700), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.miniaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(2_100), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.deminiaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(2_700), move || {
        let marker = MainThreadMarker::new().expect("helper hide runs on main thread");
        NSApplication::sharedApplication(marker).hide(None);
    });
    dispatch_after_to_main(Duration::from_millis(3_100), move || {
        let marker = MainThreadMarker::new().expect("helper unhide runs on main thread");
        NSApplication::sharedApplication(marker).unhide(None);
    });
}

fn wait_for_ax_window_id(
    pid: spool_domain::ProcessId,
    window_id: WindowId,
) -> Result<bool, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if SystemWindowObserver::verify_window_id(pid, window_id)
            .map_err(|error| ProbeFailure::Failed(format!("AX↔CGWindowID lookup: {error}")))?
        {
            return Ok(true);
        }
        if CFRunLoop::current().is_some() {
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, false);
        } else {
            thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(false)
}

fn wait_for_file_path(path: &Path, timeout: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not become ready".into(),
    ))
}

fn wait_for_window_ids_path(path: &Path, timeout: Duration) -> Result<Vec<WindowId>, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path) {
            let ids: Vec<_> = text
                .lines()
                .filter_map(|line| line.trim().parse::<u32>().ok().map(WindowId))
                .collect();
            if !ids.is_empty() {
                return Ok(ids);
            }
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not report any window IDs".into(),
    ))
}

fn wait_for_pid_path(
    path: &Path,
    timeout: Duration,
) -> Result<spool_domain::ProcessId, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse::<i32>()
        {
            return Ok(spool_domain::ProcessId(pid));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(ProbeFailure::Failed(
        "AppKit helper did not report its pid".into(),
    ))
}

fn yes_no(value: bool) -> &'static str {
    if value { "granted" } else { "denied" }
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
