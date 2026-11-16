use block2::RcBlock;
use dispatch2::{_dispatch_source_type_signal, DispatchObject, DispatchRetained, DispatchSource};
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
    Point, PointerCursor, PointerEvent, PointerEventObserving, PointerOrigin, PointerReading,
    ReconcileScheduler, Rect, RestoreService, SnapshotTarget, SpaceSwitchOutcome, SpaceSwitching,
    SplitHandleDrag, SplitOrientation, StandIn, StandInContent, StandInPresentationSpec,
    StandInPresenter, SystemEvent, SystemEventObserving, WindowFactChange, WindowFilterOptions,
    WindowId, WindowObserving, WindowReading, WindowTileState, WindowWriting, apply_layout,
    container_under, evaluate_window_state, frame_is_visible, is_offscreen,
    split_handle_placements, tiled_window_in_layer_order,
};
use spool_platform::{
    GlobalHotkeyManager, ModifierSnapshot, SystemCapture, SystemDesktop, SystemEventSources,
    SystemFocusBackdrop, SystemInteraction, SystemPointerInput, SystemStandInPresenter,
    SystemWindowObserver, SystemWindowWriter, dispatch_after_to_main,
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

#[path = "spool_system_probe/focus_floating.rs"]
mod focus_floating_probes;
#[path = "spool_system_probe/hotkeys.rs"]
mod hotkey_probes;
#[path = "spool_system_probe/interaction.rs"]
mod interaction_probes;
#[path = "spool_system_probe/restore.rs"]
mod restore_probes;

use focus_floating_probes::{
    assert_eq_rect, assert_readback, container_geometry_for, probe_floating, probe_focus,
};
use hotkey_probes::probe_global_hotkeys;
use interaction_probes::{
    center, fact_kind, post_mouse_pair_async, probe_drag_swap_and_overlays, probe_mouse_monitors,
    pump_main_loop,
};
use restore_probes::{
    ProbeDiagnostics, ProbeStandIns, probe_restore_skip_boundaries, probe_shutdown_restore_paths,
};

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
    let mut pointer_source = SystemPointerInput::new();
    let pointer_events = Arc::new(Mutex::new(Vec::<PointerEvent>::new()));
    let pointer_sink = Arc::clone(&pointer_events);
    pointer_source.set_on_pointer_event(Some(Box::new(move |event| {
        pointer_sink.lock().expect("pointer event lock").push(event);
    })));
    event_source
        .start()
        .map_err(|error| ProbeFailure::Failed(format!("start system event sources: {error}")))?;
    pointer_source.start();
    if pointer_source.pointer_monitor_count() != 2 {
        return Err(ProbeFailure::Failed(format!(
            "expected one global and one local mouse monitor, installed {}",
            pointer_source.pointer_monitor_count()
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

    // Exercise exact modifier matching before the Space-switch probe changes
    // the active desktop context. Both remain real system probes; this order
    // prevents the desktop transition from racing the synthetic key stream.
    probe_global_hotkeys(&root)?;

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
    probe_space_switch(desktop, display, spaces, active_space)?;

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

fn probe_space_switch(
    desktop: &SystemDesktop,
    display: &spool_domain::DisplayInfo,
    spaces: &[spool_domain::SpaceId],
    original: spool_domain::SpaceId,
) -> Result<(), ProbeFailure> {
    let Some(target) = spaces.iter().copied().find(|space| *space != original) else {
        println!(
            "space_switch=skipped reason:single_space managed_spaces:{} active:{}",
            spaces.len(),
            original.0
        );
        return Ok(());
    };

    let outcome = desktop.switch_space(target, &display.id);
    pump_main_loop(Duration::from_millis(700));
    let target_observed = desktop
        .current_space(&display.id)
        .map_err(|error| ProbeFailure::Failed(format!("target Space readback: {error}")))?
        == Some(target)
        && desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("target active Space: {error}")))?
            == Some(target);

    let restore = desktop.switch_space(original, &display.id);
    pump_main_loop(Duration::from_millis(700));
    let original_observed = desktop
        .current_space(&display.id)
        .map_err(|error| ProbeFailure::Failed(format!("restored Space readback: {error}")))?
        == Some(original)
        && desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("restored active Space: {error}")))?
            == Some(original);

    match (outcome, target_observed, restore, original_observed) {
        (SpaceSwitchOutcome::Switched, true, SpaceSwitchOutcome::Switched, true) => {
            println!(
                "space_switch=passed original:{} target:{} restored:{}",
                original.0, target.0, original.0
            );
            Ok(())
        }
        (SpaceSwitchOutcome::Unsupported, _, _, true) => {
            println!(
                "space_switch=skipped reason:setter_unavailable original:{} target:{}",
                original.0, target.0
            );
            Ok(())
        }
        (outcome, target_observed, restore, original_observed) => {
            Err(ProbeFailure::Failed(format!(
                "Space switch probe failed: switch={outcome:?} target_observed={target_observed} restore={restore:?} original_observed={original_observed}"
            )))
        }
    }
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
        println!("multi_display_restore=skipped reason:single_display");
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
        SystemStandInPresenter::new(SystemDesktop::new(), StandInPresentationSpec::default())
            .map_err(ProbeFailure::Failed)?;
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
    let visibility_status = id_path
        .parent()
        .expect("helper id path parent")
        .join("visibility-status");
    let _visibility_sources = install_helper_visibility_signals(window_address, visibility_status);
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

fn install_helper_visibility_signals(
    window_address: usize,
    status_path: PathBuf,
) -> Vec<DispatchRetained<DispatchSource>> {
    let mut sources = Vec::new();
    for (signal, hidden) in [(libc::SIGUSR1, true), (libc::SIGUSR2, false)] {
        unsafe { libc::signal(signal, libc::SIG_IGN) };
        let source = unsafe {
            DispatchSource::new(
                std::ptr::addr_of!(_dispatch_source_type_signal)
                    as dispatch2::dispatch_source_type_t,
                signal as usize,
                0,
                Some(dispatch2::DispatchQueue::main()),
            )
        };
        let status_path = status_path.clone();
        let block = RcBlock::new(move || {
            let marker = MainThreadMarker::new().expect("helper visibility runs on main thread");
            let application = NSApplication::sharedApplication(marker);
            if hidden {
                let window = unsafe { &*(window_address as *const NSWindow) };
                window.orderOut(None);
                let _ = fs::write(
                    &status_path,
                    format!("window-hidden visible:{}\n", window.isVisible()),
                );
            } else {
                let window = unsafe { &*(window_address as *const NSWindow) };
                window.orderFrontRegardless();
                application.unhide(None);
                let _ = fs::write(
                    &status_path,
                    format!("window-shown visible:{}\n", window.isVisible()),
                );
            }
        });
        unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&block)) };
        source.resume();
        sources.push(source);
    }
    sources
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
