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
    WindowId, WindowObserving, WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving,
    WindowTileState, WindowWriting, apply_layout, container_under, evaluate_window_state,
    frame_is_visible, is_offscreen, split_handle_placements, tiled_window_in_layer_order,
};
use spool_platform::{
    GlobalHotkeyManager, ModifierSnapshot, SystemCapture, SystemDesktop, SystemEventSources,
    SystemFocusBackdrop, SystemInteraction, SystemPointerInput, SystemStandInPresenter,
    SystemWindowObserver, SystemWindowWriter, dispatch_after_to_main,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const WINDOW_MARKER: &str = "Spool System Probe";
const MIN_SIZE: f64 = 320.0;
const MAX_SIZE: f64 = 900.0;
const EVIDENCE_DIR_ENV: &str = "SPOOL_SYSTEM_PROBE_EVIDENCE_DIR";

static JSON_OUTPUT: AtomicBool = AtomicBool::new(false);

macro_rules! probe_log {
    ($($arg:tt)*) => {
        log_probe_line(format_args!($($arg)*))
    };
}

fn log_probe_line(args: fmt::Arguments<'_>) {
    if JSON_OUTPUT.load(Ordering::Relaxed) {
        eprintln!("{args}");
    } else {
        println!("{args}");
    }
}

fn json_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
    output
}

fn emit_probe_event(event: &str) {
    if JSON_OUTPUT.load(Ordering::Relaxed) {
        println!("{event}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeCase {
    Env,
    Event,
    Ax,
    Desktop,
    Write,
    Capture,
    Input,
    Focus,
    Reconcile,
    Restore,
    Space,
    WindowSpace,
    Display,
    DisplayMove,
    FocusDisplay,
}

impl ProbeCase {
    const ALL: [Self; 15] = [
        Self::Env,
        Self::Event,
        Self::Ax,
        Self::Desktop,
        Self::Write,
        Self::Capture,
        Self::Input,
        Self::Focus,
        Self::Reconcile,
        Self::Restore,
        Self::Space,
        Self::WindowSpace,
        Self::Display,
        Self::DisplayMove,
        Self::FocusDisplay,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Env => "RM-ENV-001",
            Self::Event => "RM-EVT-001",
            Self::Ax => "RM-AX-001",
            Self::Desktop => "RM-DESKTOP-001",
            Self::Write => "RM-WRITE-001",
            Self::Capture => "RM-CAPTURE-001",
            Self::Input => "RM-INPUT-001",
            Self::Focus => "RM-FOCUS-001",
            Self::Reconcile => "RM-RECON-001",
            Self::Restore => "RM-RESTORE-001",
            Self::Space => "RM-SPACE-001",
            Self::WindowSpace => "RM-SPACE-002",
            Self::Display => "RM-DISPLAY-001",
            Self::DisplayMove => "RM-DISPLAY-003",
            Self::FocusDisplay => "RM-FOCUS-002",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.id() == value)
    }
}

#[derive(Debug, Default)]
struct ProbeOptions {
    case: Option<ProbeCase>,
    json: bool,
    list: bool,
}

fn parse_probe_options(args: &[String]) -> Result<ProbeOptions, String> {
    let mut options = ProbeOptions::default();
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => options.json = true,
            "--list" => options.list = true,
            "--case" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--case requires a regression case ID".to_string())?;
                options.case = Some(
                    ProbeCase::parse(value)
                        .ok_or_else(|| format!("unknown regression case: {value}"))?,
                );
                index += 1;
            }
            argument => return Err(format!("unknown system-probe argument: {argument}")),
        }
        index += 1;
    }
    Ok(options)
}

fn print_probe_case_list() {
    let cases = ProbeCase::ALL
        .into_iter()
        .map(|case| format!("{{\"id\":{},\"backed\":true}}", json_string(case.id())))
        .collect::<Vec<_>>()
        .join(",");
    println!("{{\"schema\":\"spool-real-machine-v1\",\"cases\":[{cases}]}}");
}

#[path = "spool_system_probe/display_migration.rs"]
mod display_migration;
#[path = "spool_system_probe/focus_display.rs"]
mod focus_display_probes;
#[path = "spool_system_probe/focus_floating.rs"]
mod focus_floating_probes;
#[path = "spool_system_probe/hotkeys.rs"]
mod hotkey_probes;
#[path = "spool_system_probe/interaction.rs"]
mod interaction_probes;
#[path = "spool_system_probe/restore.rs"]
mod restore_probes;

use display_migration::probe_container_display_move;
use focus_display_probes::probe_focus_display;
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
    let options = match parse_probe_options(&args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if options.list {
        print_probe_case_list();
        return;
    }
    JSON_OUTPUT.store(options.json, Ordering::Relaxed);
    if options.json {
        emit_probe_event(&format!(
            "{{\"event\":\"case_start\",\"case\":{},\"mode\":{}}}",
            json_string(options.case.map_or("legacy-all", ProbeCase::id)),
            json_string(if options.case.is_some() {
                "case"
            } else {
                "legacy-all"
            })
        ));
    }
    let marker = MainThreadMarker::new().expect("system probe must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    application.finishLaunching();
    let case = options.case;
    dispatch_after_to_main(Duration::from_millis(100), move || {
        report_probe_result(case, run_probe(case));
    });
    application.run();
}

fn report_probe_result(case: Option<ProbeCase>, result: Result<ProbeOutcome, ProbeFailure>) -> ! {
    let case_id = case.map_or("legacy-all", ProbeCase::id);
    match result {
        Ok(ProbeOutcome::Passed) => {
            probe_log!("system_probe=passed");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"PASS\",\"reason\":null}}",
                json_string(case_id)
            ));
            std::process::exit(0);
        }
        Ok(ProbeOutcome::Skipped(reason)) => {
            probe_log!("system_probe=skipped reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"SKIPPED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(4);
        }
        Err(ProbeFailure::Permission(message)) => {
            probe_log!("system_probe=blocked reason={message}");
            eprintln!("Accessibility permission is required for window facts: {message}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"BLOCKED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&message)
            ));
            std::process::exit(3);
        }
        Err(ProbeFailure::Failed(message)) => {
            probe_log!("system_probe=failed reason={message}");
            eprintln!("system probe failed: {message}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"FAIL\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&message)
            ));
            std::process::exit(1);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ProbeOutcome {
    Passed,
    Skipped(String),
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

fn probe_environment(desktop: &SystemDesktop) -> Result<(), ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    if displays.is_empty() {
        return Err(ProbeFailure::Failed(
            "the system reported no displays".into(),
        ));
    }
    let active_display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?;
    let space_count = active_display
        .spaces
        .as_ref()
        .map(Vec::len)
        .unwrap_or_default();
    let ordinary_space_count = active_display
        .spaces
        .as_ref()
        .map(|spaces| {
            spaces
                .iter()
                .filter(|space| space.kind == spool_domain::SpaceType::UserDesktop)
                .count()
        })
        .unwrap_or_default();
    let display_summaries = displays
        .iter()
        .map(|display| {
            let ordinary = display
                .spaces
                .as_ref()
                .map(|spaces| {
                    spaces
                        .iter()
                        .filter(|space| space.kind == spool_domain::SpaceType::UserDesktop)
                        .count()
                })
                .unwrap_or_default();
            format!(
                "{{\"id\":{},\"active\":{},\"ordinary_spaces\":{}}}",
                json_string(&display.id.0),
                display.is_active,
                ordinary
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    probe_log!(
        "environment displays:{} active_display:{} active_space:{:?} active_display_spaces:{} active_ordinary_spaces:{}",
        displays.len(),
        active_display.id.0,
        active_space,
        space_count,
        ordinary_space_count
    );
    emit_probe_event(&format!(
        "{{\"event\":\"environment\",\"display_count\":{},\"active_display\":{},\"active_space\":{},\"active_display_spaces\":{},\"active_ordinary_spaces\":{},\"displays\":[{}]}}",
        displays.len(),
        json_string(&active_display.id.0),
        active_space
            .map(|space| space.0.to_string())
            .unwrap_or_else(|| "null".into()),
        space_count,
        ordinary_space_count,
        display_summaries
    ));
    Ok(())
}

fn run_probe(case: Option<ProbeCase>) -> Result<ProbeOutcome, ProbeFailure> {
    let desktop = SystemDesktop::new();
    let permissions = desktop.permissions();
    probe_log!(
        "accessibility_permission={} screen_capture_permission={}",
        yes_no(permissions.accessibility_granted),
        yes_no(permissions.screen_capture_granted)
    );
    emit_probe_event(&format!(
        "{{\"event\":\"permissions\",\"accessibility\":{},\"screen_capture\":{}}}",
        json_string(yes_no(permissions.accessibility_granted)),
        json_string(yes_no(permissions.screen_capture_granted))
    ));
    if !permissions.accessibility_granted {
        return Err(ProbeFailure::Permission(
            "Accessibility is denied to the system probe process".into(),
        ));
    }
    let requires_screen_capture = case.is_none_or(|case| case == ProbeCase::Capture);
    if requires_screen_capture && !permissions.screen_capture_granted {
        return Err(ProbeFailure::Permission(
            "Screen Recording is denied to the system probe process".into(),
        ));
    }
    if case == Some(ProbeCase::Env) {
        probe_environment(&desktop)?;
        return Ok(ProbeOutcome::Passed);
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
        probe_log!(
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
    if let Some(application) =
        NSRunningApplication::runningApplicationWithProcessIdentifier(helper_pid.0)
    {
        let _ = application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }

    if !wait_for_ax_window_id(helper_pid, window_id)? {
        return Err(ProbeFailure::Failed(format!(
            "AX did not resolve CGWindowID #{} for pid {}",
            window_id.0, helper_pid.0
        )));
    }
    probe_log!(
        "ax_cg_window_id=matched:{} pid:{}",
        window_id.0,
        helper_pid.0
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
    probe_log!(
        "ax_window_notifications={:?}",
        expected_facts.iter().copied().collect::<Vec<_>>()
    );

    if let Some(case) = case {
        let fixture = ProbeFixture {
            desktop: &desktop,
            marker,
            window_ids: &window_ids,
            helper_pid,
            root: &root,
            events: &events,
            pointer_events: &pointer_events,
        };
        let outcome = run_selected_case(case, &fixture)?;
        observer.stop();
        event_source.stop();
        return Ok(outcome);
    }

    verify_system_events(&events)?;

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
        probe_log!("system_event_sources=applicationTerminated");
    }

    observer.stop();
    event_source.stop();
    result.map(|()| ProbeOutcome::Passed)
}

struct ProbeFixture<'a> {
    desktop: &'a SystemDesktop,
    marker: MainThreadMarker,
    window_ids: &'a [WindowId],
    helper_pid: spool_domain::ProcessId,
    root: &'a Path,
    events: &'a Rc<RefCell<Vec<SystemEvent>>>,
    pointer_events: &'a Arc<Mutex<Vec<PointerEvent>>>,
}

fn run_selected_case(
    case: ProbeCase,
    fixture: &ProbeFixture<'_>,
) -> Result<ProbeOutcome, ProbeFailure> {
    match case {
        ProbeCase::Env => unreachable!("environment case exits before AppKit fixture setup"),
        ProbeCase::Ax => Ok(ProbeOutcome::Passed),
        ProbeCase::Event => {
            verify_system_events(fixture.events)?;
            probe_mouse_monitors(
                fixture.desktop,
                fixture.marker,
                fixture.window_ids[0],
                fixture.helper_pid,
                fixture.pointer_events,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Input => {
            probe_mouse_monitors(
                fixture.desktop,
                fixture.marker,
                fixture.window_ids[0],
                fixture.helper_pid,
                fixture.pointer_events,
            )?;
            probe_global_hotkeys(fixture.root)?;
            let display = active_display(fixture.desktop)?;
            probe_drag_swap_and_overlays(
                fixture.desktop,
                fixture.window_ids,
                display.frame,
                display.visible_frame,
                fixture.pointer_events,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Desktop => {
            probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Write => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            probe_window_writes(
                fixture.desktop,
                fixture.window_ids[0],
                context.display.visible_frame,
                context.limits,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Capture => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            probe_capture_and_standin(
                fixture.desktop,
                fixture.window_ids[0],
                context.display.visible_frame,
                context.active_space,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Focus => {
            let display = active_display(fixture.desktop)?;
            probe_focus(fixture.desktop, fixture.window_ids, display.visible_frame)?;
            probe_floating(fixture.desktop, fixture.window_ids, display.visible_frame)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Reconcile => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            let writer = SystemWindowWriter::new();
            probe_manual_reconcile(
                fixture.desktop,
                &writer,
                fixture.window_ids[0],
                context.display.visible_frame,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Restore => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            probe_restore_visible_and_clamp(
                fixture.desktop,
                fixture.window_ids[0],
                fixture.window_ids[2],
                context.display.visible_frame,
            )?;
            probe_shutdown_restore_paths(fixture.desktop, fixture.window_ids, fixture.root)?;
            probe_restore_skip_boundaries(
                fixture.desktop,
                fixture.window_ids,
                fixture.helper_pid,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Space => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            let switched = probe_space_switch(
                fixture.desktop,
                &context.display,
                &context.spaces,
                context.active_space,
            )?;
            Ok(if switched {
                ProbeOutcome::Passed
            } else {
                ProbeOutcome::Skipped("Space switching requires another managed Space".into())
            })
        }
        ProbeCase::WindowSpace => {
            let context = probe_desktop_reads(fixture.desktop, fixture.window_ids)?;
            let moved = probe_window_space_move(
                fixture.desktop,
                fixture.window_ids[0],
                &context.display,
                context.active_space,
            )?;
            Ok(if moved {
                ProbeOutcome::Passed
            } else {
                ProbeOutcome::Skipped(
                    "window-to-Space move requires two managed Spaces and a writable bridge".into(),
                )
            })
        }
        ProbeCase::Display => {
            let displays = fixture
                .desktop
                .displays()
                .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
            if !displays.iter().any(|display| !display.is_active) {
                return Ok(ProbeOutcome::Skipped(
                    "multi-display restore requires a second display".into(),
                ));
            }
            probe_multidisplay_restore(fixture.desktop, fixture.window_ids[1], &displays)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::DisplayMove => {
            probe_container_display_move(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::FocusDisplay => {
            probe_focus_display(fixture.desktop, fixture.window_ids, fixture.root)
        }
    }
}

fn verify_system_events(events: &Rc<RefCell<Vec<SystemEvent>>>) -> Result<(), ProbeFailure> {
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
    probe_log!("system_event_sources=applicationActivated,hidden,unhidden");
    Ok(())
}

struct ProbeDesktopContext {
    display: spool_domain::DisplayInfo,
    limits: spool_domain::WindowLimits,
    spaces: Vec<spool_domain::SpaceId>,
    active_space: spool_domain::SpaceId,
}

fn active_display(desktop: &SystemDesktop) -> Result<spool_domain::DisplayInfo, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    displays
        .iter()
        .find(|display| display.is_active)
        .cloned()
        .or_else(|| displays.into_iter().next())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))
}

fn probe_desktop_reads(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<ProbeDesktopContext, ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    wait_for_onscreen_helper(desktop, expected_id)?;
    let mut filter = WindowFilterOptions::on_screen_any_window();
    filter.excludes_own_process_windows = false;
    let windows = desktop
        .windows(filter, None)
        .map_err(|error| ProbeFailure::Failed(format!("window enumeration: {error}")))?;
    probe_log!("window_enumeration_count={}", windows.len());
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
    probe_log!(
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
    probe_log!(
        "window_facts=title:{:?} frame:{:.0}x{:.0}",
        live.title,
        frame.size.width,
        frame.size.height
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
    probe_log!(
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
    probe_log!("window_constraints={limits:?}");

    let display = active_display(desktop)?;
    if display.visible_frame.size.width <= 0.0 || display.visible_frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "display visible frame was not measurable: {:?}",
            display.visible_frame
        )));
    }
    let spaces = display
        .spaces
        .clone()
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
    probe_log!(
        "display_space=display:{} menu_bar:{:.0} spaces:{:?} current:{:?}",
        display.id.0,
        display.menu_bar_height,
        spaces,
        display.current_space
    );

    let active_space = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("no active Space reported".into()))?;
    let space_ids = spaces.iter().map(|space| space.id).collect::<Vec<_>>();
    if !space_ids.contains(&active_space) {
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
    probe_log!(
        "space_membership=active:{} window:{:?}",
        active_space.0,
        window_spaces
    );

    let pointer = desktop
        .pointer_location()
        .map_err(|error| ProbeFailure::Failed(format!("pointer location: {error}")))?;
    if !pointer.x.is_finite() || !pointer.y.is_finite() {
        return Err(ProbeFailure::Failed(format!(
            "pointer location was not finite: {pointer:?}"
        )));
    }
    probe_log!("pointer_location={:.0},{:.0}", pointer.x, pointer.y);

    Ok(ProbeDesktopContext {
        display,
        limits,
        spaces: space_ids,
        active_space,
    })
}

fn wait_for_onscreen_helper(
    desktop: &SystemDesktop,
    expected_id: WindowId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_count = 0;
    while Instant::now() < deadline {
        let mut filter = WindowFilterOptions::on_screen_any_window();
        filter.excludes_own_process_windows = false;
        let windows = desktop.windows(filter, None).unwrap_or_default();
        last_count = windows.len();
        if windows
            .iter()
            .any(|window| window.id == expected_id && window.is_on_screen)
        {
            return Ok(());
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "helper #{} did not enter on-screen enumeration within 5s; last count={last_count}",
        expected_id.0
    )))
}

fn probe_window(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let context = probe_desktop_reads(desktop, window_ids)?;
    let expected_id = window_ids[0];
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    probe_window_writes(
        desktop,
        expected_id,
        context.display.visible_frame,
        context.limits,
    )?;
    probe_manual_reconcile(
        desktop,
        &SystemWindowWriter::new(),
        expected_id,
        context.display.visible_frame,
    )?;
    probe_restore_visible_and_clamp(
        desktop,
        window_ids[0],
        *window_ids.get(2).ok_or_else(|| {
            ProbeFailure::Failed("restore probe needs three helper windows".into())
        })?,
        context.display.visible_frame,
    )?;
    probe_multidisplay_restore(desktop, window_ids[1], &displays)?;
    let _ = probe_space_switch(
        desktop,
        &context.display,
        &context.spaces,
        context.active_space,
    )?;
    probe_capture_and_standin(
        desktop,
        expected_id,
        context.display.visible_frame,
        context.active_space,
        probe_root,
    )?;
    Ok(())
}

fn probe_space_switch(
    desktop: &SystemDesktop,
    display: &spool_domain::DisplayInfo,
    spaces: &[spool_domain::SpaceId],
    original: spool_domain::SpaceId,
) -> Result<bool, ProbeFailure> {
    let Some(target) = spaces.iter().copied().find(|space| *space != original) else {
        probe_log!(
            "space_switch=skipped reason:single_space managed_spaces:{} active:{}",
            spaces.len(),
            original.0
        );
        return Ok(false);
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
            probe_log!(
                "space_switch=passed original:{} target:{} restored:{}",
                original.0,
                target.0,
                original.0
            );
            Ok(true)
        }
        (SpaceSwitchOutcome::Unsupported, _, _, true) => {
            probe_log!(
                "space_switch=skipped reason:setter_unavailable original:{} target:{}",
                original.0,
                target.0
            );
            Ok(false)
        }
        (outcome, target_observed, restore, original_observed) => {
            Err(ProbeFailure::Failed(format!(
                "Space switch probe failed: switch={outcome:?} target_observed={target_observed} restore={restore:?} original_observed={original_observed}"
            )))
        }
    }
}

fn probe_window_space_move(
    desktop: &SystemDesktop,
    window_id: WindowId,
    display: &spool_domain::DisplayInfo,
    original: spool_domain::SpaceId,
) -> Result<bool, ProbeFailure> {
    let Some(target) = display.spaces.as_ref().and_then(|spaces| {
        spaces
            .iter()
            .map(|space| space.id)
            .find(|space| *space != original)
            .filter(|space| {
                spaces.iter().any(|candidate| {
                    candidate.id == *space && candidate.kind == spool_domain::SpaceType::UserDesktop
                })
            })
    }) else {
        probe_log!(
            "window_space_move=skipped reason:no_second_user_space window:{} active:{}",
            window_id.0,
            original.0
        );
        return Ok(false);
    };
    let move_window = |space| {
        if std::env::var_os("SPOOL_PROTOTYPE_MACHO_SPACE_MOVE").is_some_and(|value| value == "1") {
            match spool_platform::prototype_move_windows_to_space_via_macho(&[window_id], space) {
                Ok(()) => WindowSpaceMoveOutcome::Dispatched,
                Err(error) => {
                    probe_log!("prototype_macho_move_error={error}");
                    WindowSpaceMoveOutcome::Failed
                }
            }
        } else {
            desktop.move_windows_to_space(&[window_id], space)
        }
    };
    match move_window(target) {
        WindowSpaceMoveOutcome::Unsupported => {
            probe_log!(
                "window_space_move=skipped reason:bridge_unavailable window:{}",
                window_id.0
            );
            return Ok(false);
        }
        WindowSpaceMoveOutcome::Failed => {
            return Err(ProbeFailure::Failed(
                "window-to-Space bridge dispatch failed".into(),
            ));
        }
        WindowSpaceMoveOutcome::Dispatched => {}
    }
    let target_observed = wait_for_window_space(desktop, window_id, target)?;
    if !target_observed {
        probe_log!(
            "window_space_move=skipped reason:bridge_noop window:{} target:{}",
            window_id.0,
            target.0
        );
        return Ok(false);
    }
    if move_window(original) == WindowSpaceMoveOutcome::Unsupported {
        return Err(ProbeFailure::Failed(
            "window-to-Space bridge disappeared during restore".into(),
        ));
    }
    let restored = wait_for_window_space(desktop, window_id, original)?;
    if !restored {
        return Err(ProbeFailure::Failed(format!(
            "window #{} did not restore to original Space #{}",
            window_id.0, original.0
        )));
    }
    probe_log!(
        "window_space_move=passed window:{} original:{} target:{} restored:{}",
        window_id.0,
        original.0,
        target.0,
        original.0
    );
    Ok(true)
}

fn wait_for_window_space(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: spool_domain::SpaceId,
) -> Result<bool, ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let observed = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?
            .is_some_and(|spaces| spaces.contains(&expected));
        if observed {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        pump_main_loop(Duration::from_millis(50));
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
    probe_log!(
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
    probe_log!(
        "graceful_restore=systemClamp window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        clamped_id.0,
        clamped.size.width,
        clamped.size.height,
        clamped.origin.x,
        clamped.origin.y
    );
    Ok(())
}

fn probe_multidisplay_restore(
    desktop: &SystemDesktop,
    window_id: WindowId,
    displays: &[spool_domain::DisplayInfo],
) -> Result<(), ProbeFailure> {
    let Some(second_display) = displays.iter().find(|display| !display.is_active) else {
        probe_log!("multi_display_restore=skipped reason:single_display");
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
    probe_log!(
        "multi_display_restore=passed display:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        second_display.id.0,
        after.size.width,
        after.size.height,
        after.origin.x,
        after.origin.y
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
    let evidence_path = std::env::var_os(EVIDENCE_DIR_ENV).map(|directory| {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory)
            .map_err(|error| format!("create probe evidence directory: {error}"))?;
        let path = directory.join(format!(
            "screencapturekit-window-{}.png",
            helper_window_id.0
        ));
        fs::copy(&screenshot_path, &path)
            .map_err(|error| format!("preserve captured screenshot: {error}"))?;
        Ok::<_, String>(path)
    });
    let evidence_path = match evidence_path {
        Some(result) => Some(result?),
        None => None,
    };
    probe_log!(
        "screencapturekit=passed window:{} bytes:{} pixels:{}x{} path:{} evidence:{}",
        helper_window_id.0,
        screenshot.data.len(),
        screenshot.pixel_width,
        screenshot.pixel_height,
        screenshot_path.display(),
        evidence_path
            .as_deref()
            .map_or_else(|| "<temporary>".into(), |path| path.display().to_string())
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
    probe_log!(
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
    probe_log!("standin_lifecycle=presented,dismissed,idempotent_dismiss");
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
    probe_log!(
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
    probe_log!(
        "write_state=Centered window:{:.0}x{:.0} container:{:.0}x{:.0}",
        frame.size.width,
        frame.size.height,
        container_rect.size.width,
        container_rect.size.height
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
    probe_log!(
        "system_clamp=min requested:{:.0} observed:{:.0} container:{:.0}",
        frame.size.width,
        clamped.size.width,
        minimum_container.size.width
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
    probe_log!(
        "write_state=SnapshotProxy ratio:{target_aspect_ratio:.2} capture:{:.0}x{:.0}",
        best_capture_size.width,
        best_capture_size.height
    );
    probe_log!("write_state=IconOnlyProxy");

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
    probe_log!(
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
    probe_log!("appkit_helper=ready window_ids:{window_ids:?}");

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_ids_are_unique_and_parse_back_to_the_same_case() {
        let ids = ProbeCase::ALL.map(ProbeCase::id);
        let unique: BTreeSet<_> = ids.into_iter().collect();
        assert_eq!(unique.len(), ProbeCase::ALL.len());
        for case in ProbeCase::ALL {
            assert_eq!(ProbeCase::parse(case.id()), Some(case));
        }
    }

    #[test]
    fn json_arguments_select_one_case_without_changing_legacy_defaults() {
        let arguments = [
            "probe".into(),
            "--case".into(),
            "RM-AX-001".into(),
            "--json".into(),
        ];
        let options = parse_probe_options(&arguments).expect("parse probe arguments");
        assert_eq!(options.case, Some(ProbeCase::Ax));
        assert!(options.json);
        assert!(!options.list);
    }

    #[test]
    fn unknown_arguments_fail_closed() {
        let result = parse_probe_options(&["probe".into(), "--case".into(), "RM-X-999".into()]);
        assert_eq!(
            result.expect_err("unknown case must fail"),
            "unknown regression case: RM-X-999"
        );
    }
}
