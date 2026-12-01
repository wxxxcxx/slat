// Diagnostic probe harness: this binary exists to run real-machine checks and
// report failures loudly (panic / non-zero exit). Its stdout/stderr IS its
// output, and probe helpers unwrap fixtures freely; the strict tiers apply to
// product crates, not to this harness.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::print_stdout, clippy::print_stderr)]
use block2::RcBlock;
use dispatch2::{_dispatch_source_type_signal, DispatchObject, DispatchRetained, DispatchSource};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::NSRunningApplication;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSBackingStoreType, NSEventMask, NSNormalWindowLevel, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopTimer, CFRunLoopTimerContext,
    CGPoint, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType, CGMouseButton,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize, NSString};
use spool_domain::{
    BackdropCandidates, BackdropPresentationSpec, BackdropPresenting, BackdropState,
    BackdropSurface, Capture, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayId, EngineCommand, EngineCommandResult, EngineState, FloatingGeometry, FocusDirection,
    FocusOwner, GeometryOutcome, HotkeyAction, KeyBinding, KeyChord, LayoutConfig, LayoutPadding,
    PermissionReading, Point, PointerEvent, PointerEventObserving, PointerOrigin, PointerReading,
    ProcessId, ReadError, Rect, RestoreService, SpaceId, SpaceSwitchOutcome, SpaceSwitching,
    SpaceType, StandInContent, StandInPresentationSpec, StandInPresenter, SystemEvent,
    SystemEventObserving, Window, WindowFactChange, WindowFilterOptions, WindowId, WindowObserving,
    WindowReading, WindowSpaceMoving, WindowTileState, WindowWriting, evaluate_window_state,
    frame_is_visible, is_offscreen,
};
use spool_platform::{
    GlobalHotkeyManager, ModifierSnapshot, SystemCapture, SystemDesktop, SystemEventSources,
    SystemPointerInput, SystemStandInPresenter, SystemUnderlay, SystemWindowObserver,
    SystemWindowWriter, dispatch_after_to_main,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const WINDOW_MARKER: &str = "Spool System Probe";
const MIN_SIZE: f64 = 320.0;
const MAX_SIZE: f64 = 900.0;
/// Default height bound of the first two AppKit helper windows.
const MIN_HELPER_HEIGHT: f64 = 200.0;
/// The third default helper window models a real application that refuses to
/// shrink below 550pt. `RM-RESTORE-001` needs that minimum so its offscreen
/// restore is system-clamped and must still count as visible.
const TALL_HELPER_MIN_HEIGHT: f64 = 550.0;
/// Default height bound that makes the first Slot of the three-Slot Window
/// Chain `Centered`; `RM-WRITE-001` asserts it through the first helper.
const HELPER_MAX_HEIGHT: f64 = 700.0;
/// `--slot-drag-fixture` removes the maximum: the first Slot spans the full
/// visible height (about 993pt on a 1080p display) and is wider than 900pt, so
/// the default maximum would center that helper instead of tiling it, and the
/// focused Slot would no longer contain its Slot Drag Handle.
const SLOT_DRAG_MAX_SIZE: f64 = 10_000.0;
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
    InputSlotDrag,
    InputLatency,
    Profile,
    EngineLoop,
    Focus,
    Reconcile,
    Restore,
    Space,
    SpaceAnimation,
    WindowSpace,
    Display,
    DisplayMove,
    DisplayMoveRejection,
    FocusDisplay,
    Rules,
    RulesIgnore,
    RulesUndo,
    RulesDisabled,
    RulesAdopt,
}

impl ProbeCase {
    const ALL: [Self; 26] = [
        Self::Env,
        Self::Event,
        Self::Ax,
        Self::Desktop,
        Self::Write,
        Self::Capture,
        Self::Input,
        Self::InputSlotDrag,
        Self::InputLatency,
        Self::Profile,
        Self::EngineLoop,
        Self::Focus,
        Self::Reconcile,
        Self::Restore,
        Self::Space,
        Self::SpaceAnimation,
        Self::WindowSpace,
        Self::Display,
        Self::DisplayMove,
        Self::DisplayMoveRejection,
        Self::FocusDisplay,
        Self::Rules,
        Self::RulesIgnore,
        Self::RulesUndo,
        Self::RulesDisabled,
        Self::RulesAdopt,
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
            Self::InputSlotDrag => "RM-INPUT-002",
            Self::InputLatency => "RM-PERF-002",
            Self::Profile => "RM-PROFILE-001",
            Self::EngineLoop => "RM-PERF-003",
            Self::Focus => "RM-FOCUS-001",
            Self::Reconcile => "RM-RECON-001",
            Self::Restore => "RM-RESTORE-001",
            Self::Space => "RM-SPACE-001",
            Self::SpaceAnimation => "RM-SPACE-003",
            Self::WindowSpace => "RM-SPACE-002",
            Self::Display => "RM-DISPLAY-001",
            Self::DisplayMove => "RM-DISPLAY-003",
            Self::DisplayMoveRejection => "RM-DISPLAY-004",
            Self::FocusDisplay => "RM-FOCUS-002",
            Self::Rules => "RM-RULES-001",
            Self::RulesIgnore => "RM-RULES-002",
            Self::RulesUndo => "RM-RULES-004",
            Self::RulesAdopt => "RM-RULES-005",
            Self::RulesDisabled => "RM-RULES-006",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.id() == value)
    }

    /// Whether the case puts a fixture on the desktop and therefore needs the
    /// canonical user Space first. `RM-AX-001` and `RM-DESKTOP-001` only read
    /// system facts, so they must not switch the user's Space.
    const fn prepares_user_space(self) -> bool {
        !matches!(self, Self::Env | Self::Ax | Self::Desktop)
    }

    /// Whether the case also needs a second user Space to move a window into.
    const fn needs_target_user_space(self) -> bool {
        matches!(self, Self::Rules | Self::RulesUndo | Self::RulesAdopt)
    }

    /// Whether the case asserts the per-Space Underlay contract.
    ///
    /// That contract's WindowServer hit tests only answer geometrically while
    /// this process is frontmost, and the fixture activates its helper before
    /// the case runs. `run_probe` therefore runs the contract before launching
    /// the helper, and the case functions no longer call it.
    const fn uses_underlay_contract(self) -> bool {
        matches!(
            self,
            Self::InputSlotDrag | Self::InputLatency | Self::Profile
        )
    }
}
/// Read-only or write Space topology requests used by the runner's preflight.
///
/// `State` is the runner preflight's evidence read. `Switch` is a manual test
/// setup utility only: fixture cases switch through `prepare_probe_space`, and
/// the runner never invokes it, so a run cannot switch Space twice.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SpaceRequest {
    State,
    Switch { space: SpaceId, display: String },
}

#[derive(Debug, Default)]
struct ProbeOptions {
    case: Option<ProbeCase>,
    json: bool,
    list: bool,
    space: Option<SpaceRequest>,
}

fn parse_probe_options(args: &[String]) -> Result<ProbeOptions, String> {
    let mut options = ProbeOptions::default();
    let mut switch_space: Option<u64> = None;
    let mut space_display: Option<String> = None;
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
            "--space-state" => {
                if options.space.is_some() {
                    return Err("choose one of --space-state and --manual-switch-space".into());
                }
                options.space = Some(SpaceRequest::State);
            }
            "--manual-switch-space" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--manual-switch-space requires a Space ID".to_string())?;
                switch_space = Some(value.parse::<u64>().map_err(|_| {
                    format!("--manual-switch-space expects a numeric Space ID, got {value}")
                })?);
                index += 1;
            }
            "--manual-space-display" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--manual-space-display requires a display ID".to_string())?;
                space_display = Some(value.clone());
                index += 1;
            }
            argument => return Err(format!("unknown system-probe argument: {argument}")),
        }
        index += 1;
    }
    match (switch_space, space_display) {
        (Some(space), Some(display)) => {
            if options.space.is_some() {
                return Err("choose one of --space-state and --manual-switch-space".into());
            }
            options.space = Some(SpaceRequest::Switch {
                space: SpaceId(space),
                display,
            });
        }
        (Some(_), None) => {
            return Err("--manual-switch-space requires --manual-space-display".into());
        }
        (None, Some(_)) => {
            return Err("--manual-space-display requires --manual-switch-space".into());
        }
        (None, None) => {}
    }
    if options.space.is_some() && options.case.is_some() {
        return Err("Space requests cannot be combined with --case".into());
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

#[path = "spool_system_probe/display_migration/mod.rs"]
mod display_migration;
#[path = "spool_system_probe/engine_loop/mod.rs"]
mod engine_loop;
#[path = "spool_system_probe/focus_display.rs"]
mod focus_display_probes;
#[path = "spool_system_probe/focus_floating/mod.rs"]
mod focus_floating_probes;
#[path = "spool_system_probe/hotkeys/mod.rs"]
mod hotkey_probes;
#[path = "spool_system_probe/interaction/mod.rs"]
mod interaction_probes;
#[path = "spool_system_probe/reconcile/mod.rs"]
mod reconcile;
#[path = "spool_system_probe/restore/mod.rs"]
mod restore_probes;
#[path = "spool_system_probe/rules/mod.rs"]
mod rules;
#[path = "spool_system_probe/space_animation/mod.rs"]
mod space_animation_probes;
#[path = "spool_system_probe/split_space_move/mod.rs"]
mod split_space_move_probes;

use display_migration::{probe_container_display_move, probe_floating_display_move_rejection};
use engine_loop::probe_engine_loop_diagnostics;
use focus_display_probes::probe_focus_display;
use focus_floating_probes::{
    assert_eq_rect, container_geometry_for, live_frame, observed_frame, observed_window,
    probe_floating, probe_focus, probe_space, read_live_ax_facts_settled,
    read_live_ax_limits_settled, read_live_window_fact, read_on_screen_windows,
    read_windows_settled, request_write_until_applied, retry_ax_action, wait_for_live_fact,
    wait_for_live_frame, wait_for_settled_live_frame, windows_under_point_in_order,
};
use hotkey_probes::probe_global_hotkeys;
use interaction_probes::{
    center, fact_kind, post_mouse_pair_async, probe_interactive_latency, probe_mouse_monitors,
    probe_native_input_pass_through, probe_slot_drag_swap, probe_split_handle_profile_lifecycle,
    pump_main_loop, retry_settled, verify_overlay_slot_contract, verify_underlay_contract,
};
use reconcile::probe_manual_reconcile;
use restore_probes::{
    ProbeDiagnostics, probe_restore_skip_boundaries, probe_shutdown_restore_paths,
};
use rules::{
    ProbeSpacePrep, prepare_probe_space, probe_window_rule_adopt_existing,
    probe_window_rule_disabled, probe_window_rule_ignore, probe_window_rule_undo,
    probe_window_rules, restore_probe_space,
};
use split_space_move_probes::probe_window_chain_space_move;

fn main() {
    if let Some(code) = spool_platform::run_window_space_worker_if_requested() {
        std::process::exit(i32::from(code));
    }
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
    let marker = MainThreadMarker::new().expect("system probe must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    application.finishLaunching();
    if let Some(request) = options.space.clone() {
        JSON_OUTPUT.store(options.json, Ordering::Relaxed);
        run_space_request(request);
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
    let case = options.case;
    // Run the probe from a run-loop timer rather than a main-queue block. While
    // a main-queue block is on the stack, libdispatch defers nested main-queue
    // blocks and `CFRunLoopRunInMode` returns immediately, so the probe's wait
    // loops would never receive facts that observers deliver through
    // `dispatch_async_to_main` (e.g. AX window notifications).
    schedule_probe_on_run_loop(case);
    application.run();
}

fn schedule_probe_on_run_loop(case: Option<ProbeCase>) {
    unsafe extern "C-unwind" {
        fn CFAbsoluteTimeGetCurrent() -> f64;
    }

    unsafe extern "C-unwind" fn fire(_timer: *mut CFRunLoopTimer, info: *mut c_void) {
        let case = unsafe { *Box::from_raw(info.cast::<Option<ProbeCase>>()) };
        report_probe_result(case, run_probe(case));
    }

    let Some(run_loop) = CFRunLoop::current() else {
        report_probe_result(
            case,
            Err(ProbeFailure::Failed(
                "current CFRunLoop unavailable at probe start".into(),
            )),
        );
    };
    let fire_date = unsafe { CFAbsoluteTimeGetCurrent() } + 0.1;
    let info = Box::into_raw(Box::new(case));
    let mut context = CFRunLoopTimerContext {
        version: 0,
        info: info.cast(),
        retain: None,
        release: None,
        copyDescription: None,
    };
    let Some(timer) =
        (unsafe { CFRunLoopTimer::new(None, fire_date, 0.0, 0, 0, Some(fire), &mut context) })
    else {
        unsafe { drop(Box::from_raw(info)) };
        report_probe_result(
            case,
            Err(ProbeFailure::Failed(
                "probe CFRunLoopTimer was not created".into(),
            )),
        );
    };
    run_loop.add_timer(Some(&timer), unsafe { kCFRunLoopDefaultMode });
    // The run loop retains the timer; the process exits from its callback.
    std::mem::forget(timer);
}

fn space_kind_label(kind: SpaceType) -> &'static str {
    match kind {
        SpaceType::UserDesktop => "user",
        SpaceType::FullscreenApp => "fullscreen",
        SpaceType::Other(_) => "other",
    }
}

fn space_kind_for(displays: &[spool_domain::DisplayInfo], space: SpaceId) -> Option<SpaceType> {
    displays.iter().find_map(|display| {
        display
            .spaces
            .as_ref()?
            .iter()
            .find(|info| info.id == space)
            .map(|info| info.kind)
    })
}

fn optional_json_string(value: Option<&str>) -> String {
    value.map(json_string).unwrap_or_else(|| "null".into())
}

fn render_space_state(
    display_list: &[spool_domain::DisplayInfo],
    active_space: Option<SpaceId>,
) -> String {
    let displays = display_list
        .iter()
        .map(|display| {
            let spaces = match display.spaces.as_ref() {
                Some(spaces) => format!(
                    "[{}]",
                    spaces
                        .iter()
                        .map(|info| format!(
                            "{{\"id\":{},\"kind\":{},\"kind_raw\":{}}}",
                            info.id.0,
                            json_string(space_kind_label(info.kind)),
                            info.kind.raw()
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                None => "null".to_string(),
            };
            format!(
                "{{\"id\":{},\"name\":{},\"active\":{},\"current_space\":{},\"spaces\":{}}}",
                json_string(&display.id.0),
                json_string(&display.name),
                display.is_active,
                display
                    .current_space
                    .map(|space| space.0.to_string())
                    .unwrap_or_else(|| "null".into()),
                spaces
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let active_kind = active_space.and_then(|space| space_kind_for(display_list, space));
    format!(
        "{{\"active_space\":{},\"active_kind\":{},\"active_kind_raw\":{},\"displays\":[{}]}}",
        active_space
            .map(|space| space.0.to_string())
            .unwrap_or_else(|| "null".into()),
        active_kind
            .map(|kind| json_string(space_kind_label(kind)))
            .unwrap_or_else(|| "null".into()),
        active_kind
            .map(|kind| kind.raw().to_string())
            .unwrap_or_else(|| "null".into()),
        displays
    )
}

fn read_space_state(
    desktop: &SystemDesktop,
) -> Result<(Vec<spool_domain::DisplayInfo>, Option<SpaceId>), String> {
    let displays = desktop
        .displays()
        .map_err(|error| format!("display enumeration: {error}"))?;
    let active_space = desktop
        .active_space()
        .map_err(|error| format!("active Space: {error}"))?;
    Ok((displays, active_space))
}

/// Report the live Space topology, and optionally perform one explicit switch.
///
/// The runner decides which ordinary user Space to normalize to; this entry
/// point only reads and writes through the production adapter, so the switch
/// behaves exactly like a daemon-driven one (ADR-0033's system gesture).
fn run_space_request(request: SpaceRequest) -> ! {
    let desktop = SystemDesktop::new();
    let read = read_space_state(&desktop);
    let (before_displays, before_active, read_error) = match read {
        Ok((displays, active)) => (displays, active, None),
        Err(error) => (Vec::new(), None, Some(error)),
    };
    match request {
        SpaceRequest::State => {
            let status = if read_error.is_some() {
                "BLOCKED"
            } else {
                "PASS"
            };
            emit_probe_event(&format!(
                "{{\"event\":\"space_state\",\"status\":{},\"reason\":{},\"state\":{}}}",
                json_string(status),
                optional_json_string(read_error.as_deref()),
                render_space_state(&before_displays, before_active)
            ));
            std::process::exit(if status == "BLOCKED" { 3 } else { 0 });
        }
        SpaceRequest::Switch { space, display } => {
            if let Some(error) = read_error {
                emit_probe_event(&format!(
                    "{{\"event\":\"space_switch\",\"status\":\"BLOCKED\",\"reason\":{},\"outcome\":null,\"target_space\":{},\"target_display\":{},\"verified\":false,\"before\":{},\"after\":{}}}",
                    json_string(&error),
                    space.0,
                    json_string(&display),
                    render_space_state(&before_displays, before_active),
                    render_space_state(&before_displays, before_active)
                ));
                std::process::exit(3);
            }
            let display_id = DisplayId(display.clone());
            let outcome = desktop.switch_space(
                space,
                &display_id,
                spool_domain::SpaceSwitchAnimation::System,
                spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
                None,
            );
            let (after_displays, after_active, after_error) = match read_space_state(&desktop) {
                Ok((displays, active)) => (displays, active, None),
                Err(error) => (Vec::new(), None, Some(error)),
            };
            let after_kind = space_kind_for(&after_displays, space);
            let verified = after_error.is_none()
                && after_active == Some(space)
                && after_kind == Some(SpaceType::UserDesktop);
            let status = if verified { "PASS" } else { "BLOCKED" };
            let reason = if verified {
                None
            } else {
                Some(after_error.unwrap_or_else(|| {
                    format!(
                        "switch_space({}) on {} returned {} but the readback is active Space {:?} ({:?})",
                        space.0,
                        display_id.0,
                        outcome.as_str(),
                        after_active.map(|space| space.0),
                        after_kind.map(space_kind_label)
                    )
                }))
            };
            emit_probe_event(&format!(
                "{{\"event\":\"space_switch\",\"status\":{},\"reason\":{},\"outcome\":{},\"target_space\":{},\"target_display\":{},\"verified\":{},\"before\":{},\"after\":{}}}",
                json_string(status),
                optional_json_string(reason.as_deref()),
                json_string(outcome.as_str()),
                space.0,
                json_string(&display_id.0),
                verified,
                render_space_state(&before_displays, before_active),
                render_space_state(&after_displays, after_active)
            ));
            std::process::exit(if status == "BLOCKED" { 3 } else { 0 });
        }
    }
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
        Ok(ProbeOutcome::Unverified(reason)) => {
            probe_log!("system_probe=unverified reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"UNVERIFIED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(2);
        }
        Err(ProbeFailure::Unverified(reason)) => {
            probe_log!("system_probe=unverified reason={reason}");
            emit_probe_event(&format!(
                "{{\"event\":\"case_result\",\"case\":{},\"status\":\"UNVERIFIED\",\"reason\":{}}}",
                json_string(case_id),
                json_string(&reason)
            ));
            std::process::exit(2);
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
    /// The case's WindowServer/SkyLight half held, but a fact only the AX
    /// snapshot carries could not be read. This is neither a pass nor a
    /// failure: the case reports the missing fact and its reason so a
    /// transient snapshot generation never turns into a false regression.
    Unverified(String),
}

#[derive(Debug)]
enum ProbeFailure {
    Permission(String),
    /// The case asked the desktop for a fact or an action it could not finish,
    /// while every readable piece of evidence says the window still exists and
    /// the system is merely not answering (an application busy with the
    /// previous Accessibility request). It ends the case as `UNVERIFIED`
    /// instead of `FAIL`, exactly like [`ProbeOutcome::Unverified`].
    Unverified(String),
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
        persist_daemon_artifacts(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn persist_daemon_artifacts(root: &Path) {
    let Some(evidence_dir) = std::env::var_os(EVIDENCE_DIR_ENV).map(PathBuf::from) else {
        return;
    };
    if fs::create_dir_all(&evidence_dir).is_err() {
        return;
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name != "daemon.log" && name != "daemon.out" {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let artifact_name = relative.to_string_lossy().replace('/', "-");
            let _ = fs::copy(&path, evidence_dir.join(artifact_name));
        }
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
    if let Some(spaces) = active_display.spaces.as_ref() {
        let described = spaces
            .iter()
            .map(|space| format!("{}:{:?}", space.id.0, space.kind))
            .collect::<Vec<_>>()
            .join(",");
        probe_log!("environment_space_kinds={described}");
    }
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
    desktop.ensure_window_snapshot();
    desktop.commit_window_snapshot();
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
    let requires_screen_capture =
        case.is_none_or(|case| matches!(case, ProbeCase::Capture | ProbeCase::EngineLoop));
    if requires_screen_capture && !permissions.screen_capture_granted {
        return Err(ProbeFailure::Permission(
            "Screen Recording is denied to the system probe process".into(),
        ));
    }
    if case == Some(ProbeCase::Env) {
        probe_environment(&desktop)?;
        return Ok(ProbeOutcome::Passed);
    }
    // Every fixture case must create its helper windows on the same canonical
    // user Space: AXWindows lists only the active Space, and a per-Space AppKit
    // surface binds to whichever Space is frontmost when it first orders in.
    // The read-only cases keep their agent-safe promise and do not touch the
    // desktop.
    let prepared_space = match case {
        Some(case) if !case.prepares_user_space() => None,
        _ => {
            let require_target = case.is_some_and(ProbeCase::needs_target_user_space);
            match prepare_probe_space(&desktop, require_target)? {
                ProbeSpacePrep::Ready { original, .. } => Some(original),
                ProbeSpacePrep::Skip(reason) => return Ok(ProbeOutcome::Skipped(reason)),
            }
        }
    };
    let marker = MainThreadMarker::new()
        .ok_or_else(|| ProbeFailure::Failed("system probe must run on the main thread".into()))?;

    // The Underlay and Overlay-slot contracts' `NSWindow.windowNumber(at:)`
    // hit tests only run geometrically while this process is frontmost, and
    // the fixture activates its helper below. Prove the contracts here, before
    // that activation: they activate the probe, refuse to read the
    // WindowServer unless it really is frontmost, and hand activation back
    // before the helper takes the front.
    if case.is_some_and(ProbeCase::uses_underlay_contract) {
        verify_underlay_contract()?;
        verify_overlay_slot_contract()?;
    }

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
    let observation_gate_path = root.join("observation-ready");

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
    let mut open = Command::new("/usr/bin/open");
    open.arg("-n")
        .arg(&app_bundle)
        .arg("--args")
        .arg("--window-helper")
        .arg(&id_path)
        .arg(&ready_path)
        .arg(&pid_path)
        .arg(&observation_gate_path);
    if case == Some(ProbeCase::WindowSpace) {
        open.arg("--split-fixture");
    }
    if case == Some(ProbeCase::InputSlotDrag) {
        open.arg("--slot-drag-fixture");
    }
    if matches!(
        case,
        Some(
            ProbeCase::Rules
                | ProbeCase::RulesIgnore
                | ProbeCase::RulesUndo
                | ProbeCase::RulesDisabled
                | ProbeCase::RulesAdopt
        )
    ) {
        open.arg("--rule-fixture")
            .arg(root.join("rule-create-window"))
            .arg(root.join("rule-new-window-id"));
    }
    let open_status = open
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
    // Activate through the shared probe seam so only the helper app is activated
    // with empty options. Requesting the all-windows flag would raise every
    // window of the app and can move the user across Spaces (ADR-0026).
    let _ = desktop.activate_application(helper_pid);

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

    // Observe only the helper rather than every running application. Observing
    // the whole application list queues a long AX batch on the observer worker
    // and the helper's registration can then land after the fixture's first
    // window actions, which loses `appeared`.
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
    // Lifecycle check: stopping must return the observer to zero observations.
    observer.stop();
    if observer.observed_application_count() != 0 {
        return Err(ProbeFailure::Failed(format!(
            "window observer lifecycle mismatch: after_stop={}",
            observer.observed_application_count()
        )));
    }
    // A launch event can arrive after the application's first window already
    // exists, and AX never replays `AXWindowCreated` for it. Registration must
    // report the windows it enumerates as `Appeared`; measure that round trip
    // on this machine, then clear the facts so the six-kind sequence below
    // still proves that later `AXWindowCreated` notifications arrive.
    //
    // `AXWindows` only lists the active Space's windows (ADR-0034). A helper
    // launched while a fullscreen application owns the active Space creates its
    // windows on the user desktop that hosted it, so registration enumerates
    // nothing — correctly. Establish that precondition first; otherwise this
    // assertion reads a normal Space fact as a missed `Appeared`.
    let existing = &window_ids[..window_ids.len().min(3)];
    let scope =
        await_launch_registration_scope(&desktop, existing, LAUNCH_REGISTRATION_SPACE_TIMEOUT)?;
    let active_space = match scope {
        LaunchRegistrationScope::Observable { active_space } => active_space,
        LaunchRegistrationScope::Elsewhere {
            active_space,
            windows_elsewhere,
        } => {
            return Ok(ProbeOutcome::Skipped(format!(
                "launch registration requires the helper windows on the active Space: active Space \
                 #{} ({:?}) does not contain helper windows {}; `AXWindows` only lists the active \
                 Space (ADR-0034). Run the case from a user desktop Space.",
                active_space.0,
                active_space_kind(&desktop, active_space),
                describe_windows(&windows_elsewhere)
            )));
        }
        LaunchRegistrationScope::Unreadable { reason } => {
            return Ok(ProbeOutcome::Unverified(format!(
                "launch registration scope could not be established: {reason}"
            )));
        }
    };
    probe_log!(
        "launch_registration_space=active:{} kind:{:?}",
        active_space.0,
        active_space_kind(&desktop, active_space)
    );
    let registered_at = Instant::now();
    let failures = observer.observe_application_event(helper_pid);
    if let Some(failure) = failures.iter().find(|failure| failure.pid == helper_pid) {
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
    let existing_deadline = Instant::now() + LAUNCH_REGISTRATION_TIMEOUT;
    while Instant::now() < existing_deadline
        && !existing.iter().all(|window_id| {
            facts
                .borrow()
                .iter()
                .any(|fact| matches!(fact, WindowFactChange::Appeared(id) if id == window_id))
        })
    {
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.02, false);
    }
    let appeared = facts
        .borrow()
        .iter()
        .filter_map(|fact| match fact {
            WindowFactChange::Appeared(id) if existing.contains(id) => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    let missed = existing
        .iter()
        .filter(|window_id| !appeared.contains(window_id))
        .copied()
        .collect::<Vec<_>>();
    if !missed.is_empty() {
        // Evidence the old message lacked: what the observer reported, what CG
        // still sees, where the helper windows live, and which AX failures the
        // worker recorded. Without these a miss is indistinguishable from an
        // unreadable application or a wrong Space.
        let memberships = describe_window_space_reads(&desktop, existing);
        let cg_windows = helper_window_inventory_count(&desktop, helper_pid);
        let worker_failures = observer.observe_applications(&[helper_pid]);
        return Err(ProbeFailure::Failed(format!(
            "launch registration did not report existing windows as appeared: missing {missed:?}; \
             appeared {appeared:?} within {:?}; active Space #{}, helper window Spaces {memberships}; \
             CG lists {cg_windows} helper window(s); observer failures {worker_failures:?}",
            registered_at.elapsed(),
            active_space.0,
        )));
    }
    probe_log!(
        "launch_observation=appeared:{} elapsed_ms:{:.1}",
        existing.len(),
        registered_at.elapsed().as_secs_f64() * 1000.0
    );
    facts.borrow_mut().clear();
    // The helper's window fact sequence is relative to this gate, not to helper
    // launch: AX never replays `AXWindowCreated` for windows that already exist
    // when the observer attaches, so the second window must be created after
    // registration. The helper still waits 500ms after the gate, which is ample
    // for the observer worker to apply the queued `Observe` command.
    fs::write(&observation_gate_path, b"observe\n")
        .map_err(|error| format!("write observation gate: {error}"))?;

    if CFRunLoop::current().is_none() {
        return Err(ProbeFailure::Failed("current CFRunLoop unavailable".into()));
    }
    let deadline = Instant::now() + Duration::from_secs(6);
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
            && events
                .borrow()
                .iter()
                .any(|event| matches!(event, SystemEvent::ApplicationActivated(_)))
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
    wait_for_helper_settled(&desktop, window_id)?;

    if let Some(case) = case {
        // The six-kind notification contract is already asserted above. Keeping
        // the observer attached through the case would make the probe retire
        // its own snapshot generations: the helper's window actions arrive as
        // `WindowFactChange`s while the case runs, and any invalidation during
        // a 1.1-1.9s whole-session capture drops that entire generation
        // (ADR-0034). The case's contract is about reading facts, not about
        // observing them, so the observer stops before the case runs; the
        // legacy all-in-one path re-attaches it below.
        observer.stop();
        let fixture = ProbeFixture {
            desktop: &desktop,
            marker,
            window_ids: &window_ids,
            helper_pid,
            root: &root,
            events: &events,
            pointer_events: &pointer_events,
        };
        let outcome = run_selected_case(case, &fixture);
        if let Some(original) = prepared_space {
            restore_probe_space(&desktop, original);
        }
        event_source.stop();
        return outcome;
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

    let result = probe_window(&desktop, &window_ids, helper_pid, &root).and_then(|_| {
        let displays = desktop
            .displays()
            .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
        probe_focus(&desktop, &window_ids, display.visible_frame)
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
    if let Some(original) = prepared_space {
        restore_probe_space(&desktop, original);
    }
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
        ProbeCase::InputLatency => {
            probe_interactive_latency(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::InputSlotDrag => {
            probe_slot_drag_swap(fixture.desktop, fixture.window_ids, fixture.root)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Profile => {
            probe_split_handle_profile_lifecycle(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::EngineLoop => {
            probe_engine_loop_diagnostics(
                fixture.desktop,
                fixture.window_ids,
                fixture.pointer_events,
                fixture.root,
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
            probe_native_input_pass_through(
                fixture.desktop,
                &fixture.window_ids[..3],
                fixture.root,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Desktop => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            // The surface half passed; an unreadable AX half is missing
            // evidence, not a regression, so it must not read as a pass
            // either.
            Ok(match context.ax_unverified {
                Some(reason) => ProbeOutcome::Unverified(reason),
                None => ProbeOutcome::Passed,
            })
        }
        ProbeCase::Write => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            let Some(limits) = context.limits else {
                return Ok(ProbeOutcome::Unverified(
                    context
                        .ax_unverified
                        .unwrap_or_else(|| "window constraints were unreadable".into()),
                ));
            };
            probe_window_writes(
                fixture.desktop,
                fixture.window_ids[0],
                context.display.visible_frame,
                limits,
            )?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Capture => {
            // The capture contract is the ScreenCaptureKit image and the
            // stand-in's AppKit attributes plus Space membership. None of
            // those needs the helper title or size limits, so the case reads
            // only the surface preconditions and never blocks on an AX
            // snapshot generation.
            let surface =
                probe_desktop_surface(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
            probe_capture_and_standin(
                fixture.desktop,
                fixture.window_ids[0],
                surface.display.visible_frame,
                surface.active_space,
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
            probe_manual_reconcile(fixture.desktop, fixture.window_ids, fixture.root)?;
            Ok(ProbeOutcome::Passed)
        }
        ProbeCase::Restore => {
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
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
            let context =
                probe_desktop_reads(fixture.desktop, fixture.window_ids, fixture.helper_pid)?;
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
        ProbeCase::SpaceAnimation => {
            let desktop = fixture.desktop;
            let displays = desktop
                .displays()
                .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
            let display = displays
                .iter()
                .find(|display| display.is_active)
                .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
            let inventory = display
                .spaces
                .as_ref()
                .ok_or_else(|| ProbeFailure::Failed("Space inventory is unreadable".into()))?;
            // The ticket's stop condition: a machine with one ordinary user
            // Space cannot host this case. A fullscreen application Space is
            // not a stand-in, even though SkyLight lists it as managed.
            let user_spaces = inventory
                .iter()
                .filter(|space| space.kind == spool_domain::SpaceType::UserDesktop)
                .map(|space| space.id)
                .collect::<Vec<_>>();
            if user_spaces.len() < 2 {
                return Ok(ProbeOutcome::Skipped(format!(
                    "RM-SPACE-003 requires two ordinary user Spaces; found {}",
                    user_spaces.len()
                )));
            }
            let spaces = inventory.iter().map(|info| info.id).collect::<Vec<_>>();
            // The scenario matrix switches with delta -1, +1 and +2 from a
            // single source, so the source must be an ordinary user Space
            // whose managed neighbours in those directions are ordinary too.
            // The canonical first user Space is not usable in general: it has
            // no predecessor, and a fullscreen Space can sit directly after
            // it. Pick the first ordinary user Space that satisfies the whole
            // matrix instead of assuming adjacency; no candidate is BLOCKED.
            let source = (0..spaces.len())
                .filter(|index| user_spaces.contains(&spaces[*index]))
                .find(|index| {
                    [-1i32, 1, 2].iter().all(|delta| {
                        let neighbour = *index as i32 + delta;
                        neighbour >= 0
                            && spaces
                                .get(neighbour as usize)
                                .is_some_and(|target| user_spaces.contains(target))
                    })
                })
                .map(|index| spaces[index]);
            let Some(source) = source else {
                return Ok(ProbeOutcome::Skipped(format!(
                    "RM-SPACE-003 requires a user Space with ordinary neighbours at delta -1/+1/+2; managed order {spaces:?}, user Spaces {user_spaces:?}"
                )));
            };
            space_animation_probes::probe_space_animation_modes(
                desktop,
                display,
                source,
                &spaces,
                fixture.root,
            )
        }
        ProbeCase::WindowSpace => {
            probe_window_chain_space_move(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::Rules => probe_window_rules(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesIgnore => probe_window_rule_ignore(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesUndo => probe_window_rule_undo(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesDisabled => probe_window_rule_disabled(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
        ProbeCase::RulesAdopt => probe_window_rule_adopt_existing(
            fixture.desktop,
            fixture.window_ids,
            fixture.helper_pid,
            fixture.root,
        ),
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
        ProbeCase::DisplayMoveRejection => {
            probe_floating_display_move_rejection(fixture.desktop, fixture.window_ids, fixture.root)
        }
        ProbeCase::FocusDisplay => {
            probe_focus_display(fixture.desktop, fixture.window_ids, fixture.root)
        }
    }
}

fn verify_system_events(events: &Rc<RefCell<Vec<SystemEvent>>>) -> Result<(), ProbeFailure> {
    if !events
        .borrow()
        .iter()
        .any(|event| matches!(event, SystemEvent::ApplicationActivated(_)))
    {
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
    /// The two facts only the AX snapshot carries. `None` when that generation
    /// never published (or published without them); `ax_unverified` says why.
    limits: Option<spool_domain::WindowLimits>,
    spaces: Vec<spool_domain::SpaceId>,
    active_space: spool_domain::SpaceId,
    /// Why the AX-only half is missing. `None` means the title and the size
    /// limits were read and agreed with the helper contract.
    ax_unverified: Option<String>,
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

/// Facts the WindowServer, SkyLight, and AppKit answer without an AX snapshot
/// generation.
struct ProbeDesktopSurface {
    display: spool_domain::DisplayInfo,
    spaces: Vec<spool_domain::SpaceId>,
    active_space: spool_domain::SpaceId,
    helper_frame: Rect,
    /// The helper's WindowServer record, which names the owner pid the AX
    /// live reads below target.
    helper_window: Window,
}

/// The helper's window identity as the WindowServer reports it.
///
/// The CG record names the owning process, the layer, and on-screen membership,
/// so identity and layer order are provable without the AX generation. The
/// helper's AX title is a fact the case asserts, not the thing that proves the
/// case is looking at its own window: tying identity to it made every AX
/// generation that failed to publish look like a window-identity failure.
fn verify_helper_window_identity(
    windows: &[Window],
    expected_id: WindowId,
    helper_pid: ProcessId,
) -> Result<&Window, ProbeFailure> {
    let window = windows
        .iter()
        .find(|window| window.id == expected_id)
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "enumerated windows did not include helper #{}",
                expected_id.0
            ))
        })?;
    if window.pid != helper_pid {
        return Err(ProbeFailure::Failed(format!(
            "window #{} is owned by pid {}, not helper pid {}",
            expected_id.0, window.pid.0, helper_pid.0
        )));
    }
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
    Ok(window)
}

/// The surface half of the desktop preconditions.
///
/// Every read here is generation-independent on purpose: the WindowServer
/// inventory answers enumeration and bounds, SkyLight answers Spaces, and
/// AppKit answers the pointer. The probe's own AX observer retires the shared
/// snapshot on each fact change it delivers, and a full AX capture on this host
/// outlasts the warm wait, so a case that only needs surface facts (the capture
/// case) must not be able to block on that generation.
fn probe_desktop_surface(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: ProcessId,
) -> Result<ProbeDesktopSurface, ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    wait_for_onscreen_helper(desktop, expected_id)?;
    // The helper runs in its own process and is on screen, so the
    // WindowServer inventory can answer this enumeration without the AX
    // generation.
    let windows = read_on_screen_windows(desktop, "window enumeration")?;
    probe_log!("window_enumeration_count={}", windows.len());
    let window = verify_helper_window_identity(&windows, expected_id, helper_pid)?;
    probe_log!(
        "window_enumeration=id:{} pid:{} app:{} layer:{:?} onscreen:true",
        window.id.0,
        window.pid.0,
        window.app_name.as_deref().unwrap_or("<unknown>"),
        window.layer
    );

    // A frame assertion only needs origin and size, and the WindowServer
    // reports both for the same `CGWindowID` without a snapshot generation.
    let (_, frame) = observed_window(desktop, expected_id, "helper window")?;
    if frame.size.width <= 0.0 || frame.size.height <= 0.0 {
        return Err(ProbeFailure::Failed(format!(
            "helper frame was not measurable: {frame:?}"
        )));
    }

    let center = Point::new(
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    // Read the WindowServer's own front-to-back order instead of filtering the
    // AX snapshot by bounds: `OptionOnScreenOnly` is the list whose order is
    // the stacking order, and it needs no snapshot generation.
    let layer_order = desktop
        .window_hit_test_order()
        .map_err(|error| ProbeFailure::Failed(format!("pointer layer order: {error}")))?;
    let layer_order = windows_under_point_in_order(&layer_order, center);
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

    Ok(ProbeDesktopSurface {
        display,
        spaces: space_ids,
        active_space,
        helper_frame: frame,
        helper_window: window.clone(),
    })
}

/// What one AX-only fact read proves.
///
/// `Unverified` and `Mismatch` are deliberately different: a generation that
/// never published says nothing about the helper, while a published fact that
/// disagrees with the helper contract is a real regression.
#[derive(Debug, PartialEq, Eq)]
enum AxFactVerdict<T> {
    Verified(T),
    Unverified(String),
    Mismatch(String),
}

/// Turn a failed AX-fact read into the reason an `UNVERIFIED` case records.
///
/// A permission failure stays a permission failure: a case that cannot read
/// Accessibility at all is `BLOCKED`, not merely unverified.
fn unverified_reason(failure: ProbeFailure) -> Result<String, ProbeFailure> {
    match failure {
        ProbeFailure::Permission(message) => Err(ProbeFailure::Permission(message)),
        ProbeFailure::Unverified(reason) => Err(ProbeFailure::Unverified(reason)),
        ProbeFailure::Failed(message) => Ok(message),
    }
}

/// Decide what a settled live-window read proves about the helper.
///
/// Identity is still checked here (`pid`), because this is the one read that
/// names the window's owner from AX; the WindowServer identity assertion in
/// [`probe_desktop_surface`] is the one that no longer needs a generation.
fn classify_live_window(
    expected_id: WindowId,
    helper_pid: ProcessId,
    live: Result<spool_domain::LiveWindow, String>,
) -> AxFactVerdict<String> {
    match live {
        Ok(live) if live.window.pid != helper_pid => AxFactVerdict::Mismatch(format!(
            "window #{} is owned by pid {}, not helper pid {}",
            expected_id.0, live.window.pid.0, helper_pid.0
        )),
        Ok(live) => match live.title.as_deref() {
            Some(title) if title.starts_with(WINDOW_MARKER) => {
                AxFactVerdict::Verified(title.to_string())
            }
            Some(title) => AxFactVerdict::Mismatch(format!("helper title mismatch: {title:?}")),
            None => AxFactVerdict::Unverified(format!(
                "the published AX generation carried no AXTitle for helper #{}",
                expected_id.0
            )),
        },
        Err(error) => AxFactVerdict::Unverified(format!("window facts: {error}")),
    }
}

/// The desktop preconditions for the cases whose contract includes the helper
/// title and size limits.
///
/// Title and size limits are read as live facts for the helper's own window
/// instead of through the shared snapshot generation. A whole-session AX
/// capture measured 1.1-1.9s on the reference host and publishes only when no
/// window-fact notification arrives while it runs, so waiting for it turns two
/// cheap reads into a timeout; the probe's fixture itself emits the six-kind
/// notification storm right before the case. See
/// [`read_live_ax_facts_settled`].
///
/// A read that still fails leaves the WindowServer/SkyLight half of the case
/// intact: the caller reports `UNVERIFIED` with the reason instead of turning a
/// transient AX failure into a case failure.
fn probe_desktop_reads(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    helper_pid: ProcessId,
) -> Result<ProbeDesktopContext, ProbeFailure> {
    let expected_id = *window_ids
        .first()
        .ok_or_else(|| ProbeFailure::Failed("helper reported no windows".into()))?;
    let surface = probe_desktop_surface(desktop, window_ids, helper_pid)?;
    let window = &surface.helper_window;

    let live = match read_live_ax_facts_settled(desktop, window, "window facts") {
        Ok(live) => Ok(live),
        Err(failure) => Err(unverified_reason(failure)?),
    };
    let mut ax_unverified = None;
    match classify_live_window(expected_id, helper_pid, live) {
        AxFactVerdict::Verified(title) => probe_log!(
            "window_facts=title:{title:?} frame:{:.0}x{:.0} source:ax-live",
            surface.helper_frame.size.width,
            surface.helper_frame.size.height
        ),
        AxFactVerdict::Mismatch(reason) => return Err(ProbeFailure::Failed(reason)),
        AxFactVerdict::Unverified(reason) => ax_unverified = Some(reason),
    }

    // The title names the same application the limits do; if AX did not answer
    // for the title at all, the second read would only repeat the failure.
    let limits = match ax_unverified {
        Some(_) => None,
        None => match read_live_ax_limits_settled(desktop, window, "window constraints") {
            Ok(limits)
                if limits.min_width == Some(MIN_SIZE)
                    && limits.min_height == Some(MIN_HELPER_HEIGHT)
                    && limits.max_width == Some(MAX_SIZE)
                    && limits.max_height == Some(HELPER_MAX_HEIGHT) =>
            {
                probe_log!("window_constraints={limits:?}");
                Some(limits)
            }
            Ok(limits) => {
                return Err(ProbeFailure::Failed(format!(
                    "window constraints mismatch: {limits:?}"
                )));
            }
            Err(failure) => {
                ax_unverified = Some(format!(
                    "window constraints: {}",
                    unverified_reason(failure)?
                ));
                None
            }
        },
    };

    Ok(ProbeDesktopContext {
        display: surface.display,
        limits,
        spaces: surface.spaces,
        active_space: surface.active_space,
        ax_unverified,
    })
}

fn wait_for_onscreen_helper(
    desktop: &SystemDesktop,
    expected_id: WindowId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_count = 0;
    while Instant::now() < deadline {
        let windows = read_on_screen_windows(desktop, "helper enumeration").unwrap_or_default();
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
    helper_pid: ProcessId,
    probe_root: &Path,
) -> Result<(), ProbeFailure> {
    let context = probe_desktop_reads(desktop, window_ids, helper_pid)?;
    let expected_id = window_ids[0];
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    // The legacy all-in-one pass is not a regression case, so it has no
    // UNVERIFIED status to report: it needs the constraints to run its write
    // assertions and fails closed when the AX generation never published.
    let limits = context.limits.ok_or_else(|| {
        ProbeFailure::Failed(
            context
                .ax_unverified
                .unwrap_or_else(|| "window constraints were unreadable".into()),
        )
    })?;
    probe_window_writes(desktop, expected_id, context.display.visible_frame, limits)?;
    probe_manual_reconcile(desktop, window_ids, probe_root)?;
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

    let outcome = desktop.switch_space(
        target,
        &display.id,
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
    pump_main_loop(Duration::from_millis(700));
    let target_observed = desktop
        .current_space(&display.id)
        .map_err(|error| ProbeFailure::Failed(format!("target Space readback: {error}")))?
        == Some(target)
        && desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("target active Space: {error}")))?
            == Some(target);

    let restore = desktop.switch_space(
        original,
        &display.id,
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
        None,
    );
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

/// Wait until the helper's first window stops moving.
///
/// The fixture ends its window-fact sequence with a minimize/deminiaturize
/// cycle. The `restored` notification the probe waits for arrives while AppKit
/// is still putting the window back, and the WindowServer keeps reporting
/// intermediate frames for well over a second. A case that starts in that
/// window parks or writes the helper and then races the animation: the
/// WindowServer frame keeps changing under the assertion, and the application
/// answers `cannotComplete` to Accessibility while it animates. Three identical
/// WindowServer frames in a row is the settled state the cases are written
/// against.
fn wait_for_helper_settled(
    desktop: &SystemDesktop,
    window_id: WindowId,
) -> Result<(), ProbeFailure> {
    let mut previous = None;
    let mut identical = 0;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = None;
    while Instant::now() < deadline {
        let frame = desktop.window_server_frame(window_id);
        if frame.is_some() && frame == previous {
            identical += 1;
            if identical >= 2 {
                probe_log!("helper_settled frame:{frame:?}");
                return Ok(());
            }
        } else {
            identical = 0;
        }
        last = frame;
        previous = frame;
        pump_main_loop(Duration::from_millis(150));
    }
    Err(ProbeFailure::Failed(format!(
        "helper window #{} never stopped moving; last WindowServer frame {last:?}",
        window_id.0
    )))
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
    retry_ax_action(desktop, visible_id, "park visible-restore probe", || {
        writer.park(visible_id, offscreen)
    })?;
    // The application owns when the parked write lands, so poll the live frame
    // — read for this one window, never from the shared snapshot generation
    // this probe's own writes keep retiring.
    let parked = wait_for_live_frame(desktop, visible_id, "parked frame", |frame| {
        is_offscreen(frame, &[visible_frame])
    })?;
    if !is_offscreen(parked, &[visible_frame]) {
        return Err(ProbeFailure::Failed(format!(
            "the restore probe could not park the helper offscreen: {parked:?}"
        )));
    }
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[visible_id], &[visible_id]);
    let restored = match wait_for_live_frame(desktop, visible_id, "restored frame", |frame| {
        frame_is_visible(frame, &[visible_frame])
    }) {
        Ok(frame) if unrestored == 0 => frame,
        Ok(frame) => {
            return Err(ProbeFailure::Failed(format!(
                "graceful restore did not place helper #{} in the visible area: unrestored={unrestored} frame={frame:?}",
                visible_id.0
            )));
        }
        Err(ProbeFailure::Failed(reason)) => {
            return Err(ProbeFailure::Failed(format!(
                "{reason}; unrestored={unrestored}"
            )));
        }
        Err(other) => return Err(other),
    };
    probe_log!(
        "graceful_restore=visible window:{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        visible_id.0,
        restored.size.width,
        restored.size.height,
        restored.origin.x,
        restored.origin.y
    );

    retry_ax_action(desktop, clamped_id, "park clamped-restore probe", || {
        writer.park(clamped_id, offscreen)
    })?;
    let unrestored = service.graceful_restore(&[clamped_id], &[clamped_id]);
    let clamped = live_frame(desktop, clamped_id, "clamped frame readback")?;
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
    retry_ax_action(desktop, window_id, "move helper to second display", || {
        writer.place(window_id, destination, false)
    })?;
    let before = wait_for_live_frame(desktop, window_id, "second-display readback", |frame| {
        frame_is_visible(frame, &[visible])
    })?;
    let diagnostics = ProbeDiagnostics::default();
    let service = RestoreService::new(desktop, desktop, &writer, &diagnostics);
    let unrestored = service.graceful_restore(&[window_id], &[]);
    let after = live_frame(desktop, window_id, "second-display restore readback")?;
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

#[derive(Debug, PartialEq)]
struct StandInPresentationFields {
    level: i64,
    transient: bool,
    managed: bool,
    can_join_all_spaces: bool,
    animation_behavior: i64,
    has_shadow: bool,
    corner_radius: f64,
    masks_to_bounds: bool,
    stretches_snapshot: bool,
    snapshot_fills_bounds: bool,
    badge: spool_platform::StandInBadgeAttributes,
}

impl From<&spool_platform::StandInWindowAttributes> for StandInPresentationFields {
    fn from(attributes: &spool_platform::StandInWindowAttributes) -> Self {
        Self {
            level: attributes.level,
            transient: attributes.transient,
            managed: attributes.managed,
            can_join_all_spaces: attributes.can_join_all_spaces,
            animation_behavior: attributes.animation_behavior,
            has_shadow: attributes.has_shadow,
            corner_radius: attributes.corner_radius,
            masks_to_bounds: attributes.masks_to_bounds,
            stretches_snapshot: attributes.stretches_snapshot,
            snapshot_fills_bounds: attributes.snapshot_fills_bounds,
            badge: attributes.badge,
        }
    }
}

/// The proxy inventory is the only fact that separates "the proxy window
/// exists" from "the proxy is presented": every presented set stays keyed by
/// the presentation, so a hidden-but-resident proxy appears here and nowhere
/// else (ADR-0038 §5). The probe asserts the two counts agree with the live
/// presenter instead of trusting the retirement policy of the day.
fn assert_proxy_inventory(
    presenter: &SystemStandInPresenter,
    stage: &str,
) -> Result<(), ProbeFailure> {
    let inventory = presenter.proxy_inventory();
    let shown_from_states = inventory.proxies.iter().filter(|proxy| proxy.shown).count();
    if inventory.resident != inventory.proxies.len()
        || inventory.shown != shown_from_states
        || inventory.shown != presenter.presented_count()
        || inventory.resident < inventory.shown
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in proxy inventory disagrees with its states at `{stage}`: {inventory:?} presented:{}",
            presenter.presented_count()
        )));
    }
    probe_log!(
        "standin_proxies=pass stage:{stage} resident:{} shown:{}",
        inventory.resident,
        inventory.shown
    );
    Ok(())
}

fn standin_attributes(
    presenter: &SystemStandInPresenter,
    stand_in: WindowId,
    stage: &str,
) -> Result<spool_platform::StandInWindowAttributes, ProbeFailure> {
    presenter
        .window_attributes(stand_in)
        .ok_or_else(|| ProbeFailure::Failed(format!("{stage} stand-in window was not found")))
}

fn assert_standin_badge(
    attributes: &spool_platform::StandInWindowAttributes,
    container: Rect,
    presentation: StandInPresentationSpec,
    stage: &str,
) -> Result<(), ProbeFailure> {
    let badge = attributes.badge;
    if badge.hidden {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is hidden: {attributes:?}"
        )));
    }
    let Some(owner_pid) = badge.owner_pid else {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge has no owner pid, so no application icon could be loaded: {attributes:?}"
        )));
    };
    if !badge.has_image {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge did not load an icon for owner pid {}: {attributes:?}",
            owner_pid.0
        )));
    }
    if !badge.above_snapshot {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is not layered above the snapshot: {attributes:?}"
        )));
    }
    let side = (container.size.width.min(container.size.height) * presentation.icon_side_fraction)
        .min(presentation.icon_max_side);
    let expected = Rect::new(
        (container.size.width - side) / 2.0,
        (container.size.height - side) / 2.0,
        side,
        side,
    );
    let frame = badge.frame;
    let tolerance = 1e-6;
    if (frame.origin.x - expected.origin.x).abs() > tolerance
        || (frame.origin.y - expected.origin.y).abs() > tolerance
        || (frame.size.width - expected.size.width).abs() > tolerance
        || (frame.size.height - expected.size.height).abs() > tolerance
    {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge is not centered at the fixed ratio: expected {expected:?}, got {frame:?}"
        )));
    }
    if frame.size.width > presentation.icon_max_side + tolerance
        || frame.size.height > presentation.icon_max_side + tolerance
    {
        return Err(ProbeFailure::Failed(format!(
            "{stage} stand-in badge exceeds {}pt: {frame:?}",
            presentation.icon_max_side
        )));
    }
    probe_log!(
        "standin_badge={stage} frame:{:.0}x{:.0} at {:.0},{:.0} visible:{} above_snapshot:{} owner_pid:{}",
        frame.size.width,
        frame.size.height,
        frame.origin.x,
        frame.origin.y,
        !badge.hidden,
        badge.above_snapshot,
        owner_pid.0
    );
    Ok(())
}

/// Explains a badge with no image: was the owner process resolved at all, does
/// it have a running application, and does that application expose an icon?
fn log_standin_icon_diagnostic(desktop: &SystemDesktop, helper_window_id: WindowId) {
    let ax = desktop.live_window(helper_window_id);
    let cg_pid = desktop
        .window_rects(None)
        .ok()
        .and_then(|windows| {
            windows
                .into_iter()
                .find(|window| window.id == helper_window_id)
        })
        .map(|window| window.pid);
    let resolved = ax
        .as_ref()
        .ok()
        .and_then(|live| live.as_ref())
        .map(|live| live.window.pid)
        .filter(|pid| pid.0 > 0)
        .or_else(|| cg_pid.filter(|pid| pid.0 > 0));
    let application = resolved
        .and_then(|pid| NSRunningApplication::runningApplicationWithProcessIdentifier(pid.0));
    probe_log!(
        "standin_icon_diag ax:{} cg_pid:{} resolved_pid:{} app_present:{} bundle:{:?} icon_present:{}",
        match &ax {
            Ok(Some(live)) => format!("ok pid:{}", live.window.pid.0),
            Ok(None) => "missing".to_string(),
            Err(error) => format!("error {error}"),
        },
        cg_pid
            .map(|pid| pid.0.to_string())
            .unwrap_or_else(|| "none".into()),
        resolved
            .map(|pid| pid.0.to_string())
            .unwrap_or_else(|| "none".into()),
        application.is_some(),
        application
            .as_ref()
            .and_then(|application| application.bundleIdentifier())
            .map(|identifier| identifier.to_string()),
        application
            .as_ref()
            .and_then(|application| application.icon())
            .is_some(),
    );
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

    let presentation = StandInPresentationSpec::default();
    let mut presenter = SystemStandInPresenter::new(
        SystemDesktop::new(),
        presentation,
        spool_domain::StandInControlsPresentationSpec::default(),
    )
    .map_err(ProbeFailure::Failed)?;
    let standin_rect = Rect::new(
        visible_frame.origin.x + 40.0,
        visible_frame.origin.y + 40.0,
        320.0,
        180.0,
    );
    log_standin_icon_diagnostic(desktop, helper_window_id);
    presenter.present(
        helper_window_id,
        standin_rect,
        StandInContent::Snapshot(None),
    );
    assert_proxy_inventory(&presenter, "production")?;
    let before_snapshot = standin_attributes(&presenter, helper_window_id, "production")?;
    assert_standin_badge(
        &before_snapshot,
        standin_rect,
        presentation,
        "before_snapshot",
    )?;
    presenter.present(
        helper_window_id,
        standin_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let attributes = standin_attributes(&presenter, helper_window_id, "production")?;
    assert_standin_badge(&attributes, standin_rect, presentation, "with_snapshot")?;
    let small_rect = Rect::new(standin_rect.origin.x, standin_rect.origin.y, 120.0, 100.0);
    presenter.present(
        helper_window_id,
        small_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let small_attributes = standin_attributes(&presenter, helper_window_id, "small")?;
    assert_standin_badge(
        &small_attributes,
        small_rect,
        presentation,
        "small_container",
    )?;
    presenter.present(
        helper_window_id,
        standin_rect,
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    // These fields are read from the live NSWindow this process presented, not
    // from the AX snapshot, so the collection-behavior contract is verifiable
    // even while a snapshot generation is warming. Do not move this assertion
    // onto `live_window` / `size_limits`: those are AX reads and would turn an
    // evidence-source stall into a false product failure.
    if attributes.level != 0
        || !attributes.transient
        || attributes.managed
        || attributes.can_join_all_spaces
        || attributes.animation_behavior != NSWindowAnimationBehavior::None.0 as i64
        || !attributes.has_shadow
    {
        return Err(ProbeFailure::Failed(format!(
            "stand-in NSWindow attributes mismatch: {attributes:?}"
        )));
    }
    let standin_spaces = desktop
        .spaces_of_window(attributes.window_id)
        .map_err(|error| format!("stand-in Space membership: {error}"))?;
    // A transient window that SkyLight reports in no Space says nothing about
    // the contract; `transient: true` and `can_join_all_spaces: false` above
    // are the asserted facts. Record the skip instead of letting the empty
    // list read like a membership that was checked.
    if standin_spaces.as_ref().is_none_or(Vec::is_empty) {
        probe_log!(
            "standin_space_membership=unverified reason:skylight-reported-no-space window:{}",
            attributes.window_id.0
        );
    }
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
        "standin_window=id:{} level:{} transient:{} managed:{} can_join_all_spaces:{} animation_behavior:{} has_shadow:{} spaces:{:?}",
        attributes.window_id.0,
        attributes.level,
        attributes.transient,
        attributes.managed,
        attributes.can_join_all_spaces,
        attributes.animation_behavior,
        attributes.has_shadow,
        standin_spaces
    );
    presenter.dismiss(helper_window_id);
    presenter.dismiss(helper_window_id);
    if presenter.presented_count() != 0 {
        return Err(ProbeFailure::Failed(
            "stand-in dismissal did not destroy the window exactly once".into(),
        ));
    }
    assert_proxy_inventory(&presenter, "dismissed")?;
    // Recreate the production stand-in and re-read the same attributes. A
    // one-shot check could pass while later windows silently fall back to the
    // AppKit default animation behavior.
    presenter.present(
        helper_window_id,
        standin_rect,
        StandInContent::Snapshot(Some(screenshot)),
    );
    assert_proxy_inventory(&presenter, "recreated")?;
    let recreated = standin_attributes(&presenter, helper_window_id, "recreated")?;
    if StandInPresentationFields::from(&recreated) != StandInPresentationFields::from(&attributes) {
        return Err(ProbeFailure::Failed(format!(
            "recreated stand-in attributes drifted: before={attributes:?} after={recreated:?}"
        )));
    }
    probe_log!(
        "standin_window_recreated=id:{} animation_behavior:{} has_shadow:{}",
        recreated.window_id.0,
        recreated.animation_behavior,
        recreated.has_shadow
    );
    presenter.dismiss(helper_window_id);
    probe_log!("standin_lifecycle=presented,dismissed,idempotent_dismiss,recreated,dismissed");
    Ok(())
}

fn probe_window_writes(
    desktop: &SystemDesktop,
    window_id: WindowId,
    visible_frame: Rect,
    limits: spool_domain::WindowLimits,
) -> Result<(), ProbeFailure> {
    let writer = SystemWindowWriter::new();
    let space = probe_space(desktop)?;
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
    request_write_until_applied(desktop, &writer, window_id, normal_container, "Normal")?;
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
    let before = container_geometry_for(space, window_id, centered_container);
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
    request_write_until_applied(desktop, &writer, window_id, frame, "Centered")?;
    let after = container_geometry_for(space, window_id, centered_container);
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
    let minimum_before = container_geometry_for(space, window_id, minimum_container);
    let minimum_state = evaluate_window_state(limits, minimum_container, visible_frame, &config);
    let WindowTileState::Centered { frame, .. } = minimum_state else {
        return Err(ProbeFailure::Failed(format!(
            "minimum-clamp probe selected the wrong state: {minimum_state:?}"
        )));
    };
    request_write_until_applied(desktop, &writer, window_id, frame, "minimum-clamp")?;
    let clamped = observed_frame(desktop, window_id, "minimum-clamp")?;
    if clamped.size.width + spool_domain::SIZE_TOLERANCE < MIN_SIZE {
        return Err(ProbeFailure::Failed(format!(
            "system minimum clamp was not observed: {:?}",
            clamped.size
        )));
    }
    let minimum_after = container_geometry_for(space, window_id, minimum_container);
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
    // A container well below the minimum and below the removed icon-only
    // threshold still selects the single snapshot proxy state with a capture
    // target.
    let tiny_state = evaluate_window_state(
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
    let WindowTileState::SnapshotProxy {
        target_aspect_ratio: tiny_ratio,
        best_capture_size: tiny_capture_size,
        ..
    } = tiny_state
    else {
        return Err(ProbeFailure::Failed(format!(
            "small-container proxy probe selected the wrong state: {tiny_state:?}"
        )));
    };
    probe_log!(
        "write_state=SnapshotProxy ratio:{target_aspect_ratio:.2} capture:{:.0}x{:.0}",
        best_capture_size.width,
        best_capture_size.height
    );
    probe_log!(
        "write_state=SnapshotProxy small_container ratio:{tiny_ratio:.2} capture:{:.0}x{:.0}",
        tiny_capture_size.width,
        tiny_capture_size.height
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

/// Size limits the AppKit helper gives its Resizable windows: `(min_height,
/// max_width, max_height)`. All of them share `MIN_SIZE` as the minimum width.
///
/// `index` is the 1-based helper window number. The default fixture's third
/// window is the tall application-clamp model; the `--slot-drag-fixture`
/// variant gives every window the same small minimum and no effective maximum
/// so all three tile into the default three-Slot Window Chain.
fn helper_window_limits(index: usize, slot_drag_fixture: bool) -> (f64, f64, f64) {
    let minimum_height = if !slot_drag_fixture && index == 3 {
        TALL_HELPER_MIN_HEIGHT
    } else {
        MIN_HELPER_HEIGHT
    };
    if slot_drag_fixture {
        (minimum_height, SLOT_DRAG_MAX_SIZE, SLOT_DRAG_MAX_SIZE)
    } else {
        (minimum_height, MAX_SIZE, HELPER_MAX_HEIGHT)
    }
}

fn run_window_helper(args: &[String]) {
    let id_path = Path::new(args.get(2).expect("window id path"));
    let ready_path = Path::new(args.get(3).expect("ready path"));
    let _pid_path = Path::new(args.get(4).expect("pid path"));
    let observation_gate_path = PathBuf::from(args.get(5).expect("observation gate path"));
    let split_fixture = args.iter().any(|arg| arg == "--split-fixture");
    let slot_drag_fixture = args.iter().any(|arg| arg == "--slot-drag-fixture");
    let rule_fixture = args
        .iter()
        .position(|arg| arg == "--rule-fixture")
        .and_then(|index| {
            Some((
                PathBuf::from(args.get(index + 1)?),
                PathBuf::from(args.get(index + 2)?),
            ))
        });
    let marker = MainThreadMarker::new().expect("AppKit helper must run on the main thread");
    let application = NSApplication::sharedApplication(marker);
    application.finishLaunching();
    let mut windows = Vec::new();
    let mut window_limits = Vec::new();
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
        let (minimum_height, max_width, max_height) =
            helper_window_limits(index, slot_drag_fixture);
        let maximum = NSSize::new(max_width, max_height);
        window.setMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setMaxSize(maximum);
        window.setContentMinSize(NSSize::new(MIN_SIZE, minimum_height));
        window.setContentMaxSize(maximum);
        window_limits.push(format!(
            "{}:{:.0}x{:.0}-{:.0}x{:.0}",
            index, MIN_SIZE, minimum_height, max_width, max_height
        ));
        unsafe { window.setReleasedWhenClosed(false) };
        window.orderFrontRegardless();
        windows.push(window);
    }
    if !split_fixture {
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
    }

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
    probe_log!(
        "appkit_helper=ready window_ids:{window_ids:?} slot_drag_fixture:{slot_drag_fixture} limits:[{}]",
        window_limits.join(" ")
    );

    // The rule fixture can drive any of the helper's windows, including these
    // startup windows: a window that already exists when the daemon starts is
    // the only kind RM-RULES-005 can use. Each raw pointer carries its own
    // retain and stays valid for the helper's lifetime.
    RULE_FIXTURE_WINDOWS.with(|registry| {
        let mut registry = registry.borrow_mut();
        for window in &windows {
            registry.push((
                window.windowNumber() as u32,
                Retained::into_raw(window.clone()) as usize,
            ));
        }
    });

    let window_address = Retained::into_raw(windows.remove(0)) as usize;
    for window in windows {
        let _ = Retained::into_raw(window);
    }
    let visibility_status = id_path
        .parent()
        .expect("helper id path parent")
        .join("visibility-status");
    let _visibility_sources = install_helper_visibility_signals(window_address, visibility_status);
    if let Some((trigger, new_id)) = rule_fixture {
        await_rule_window_request(trigger, new_id);
    }
    await_observation_gate(window_address, observation_gate_path);
    application.run();
}

/// Holds the helper's window fact sequence until the probe confirms that its
/// AX observer is attached. Without this the second window (and the move that
/// precedes the other facts) can be created before registration, and AX does
/// not replay `AXWindowCreated` for existing windows.
fn await_observation_gate(window_address: usize, gate_path: PathBuf) {
    dispatch_after_to_main(Duration::from_millis(25), move || {
        if gate_path.exists() {
            probe_log!("appkit_helper=observation-gate-open");
            schedule_helper_window_facts(window_address);
            return;
        }
        await_observation_gate(window_address, gate_path);
    });
}

thread_local! {
    /// Rule-fixture windows by CGWindowID, as retained raw pointers. The
    /// fixture keeps every window alive for the probe's lifetime, so a
    /// pointer remains valid while the probe drives minimize/restore.
    static RULE_FIXTURE_WINDOWS: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}

enum RuleFixtureRequest {
    Create(String),
    Minimize(u32),
    Restore(u32),
}

/// One line from the rule fixture trigger. A bare title keeps creating a
/// window; `minimize <id>` / `restore <id>` drive a window the fixture
/// already created (RM-RULES-005's deferred window).
fn parse_rule_fixture_request(line: &str) -> RuleFixtureRequest {
    if let Some(id) = line.strip_prefix("minimize ")
        && let Ok(id) = id.trim().parse::<u32>()
    {
        return RuleFixtureRequest::Minimize(id);
    }
    if let Some(id) = line.strip_prefix("restore ")
        && let Ok(id) = id.trim().parse::<u32>()
    {
        return RuleFixtureRequest::Restore(id);
    }
    RuleFixtureRequest::Create(line.to_owned())
}

fn with_rule_fixture_window(window_id: u32, apply: impl FnOnce(&NSWindow)) -> bool {
    let pointer = RULE_FIXTURE_WINDOWS.with(|windows| {
        windows
            .borrow()
            .iter()
            .find(|(id, _)| *id == window_id)
            .map(|(_, pointer)| *pointer)
    });
    let Some(pointer) = pointer else {
        return false;
    };
    let window = unsafe { &*(pointer as *const NSWindow) };
    apply(window);
    true
}

/// Creates one fixture window per request so a window-rule probe can produce
/// a window *after* its temporary daemon is already running, and drives
/// `minimize <id>` / `restore <id>` for a window it created earlier. The
/// request file names the request; the answer file carries the new CGWindowID.
fn await_rule_window_request(trigger_path: PathBuf, id_path: PathBuf) {
    dispatch_after_to_main(Duration::from_millis(25), move || {
        if let Ok(request) = fs::read_to_string(&trigger_path) {
            let _ = fs::remove_file(&trigger_path);
            let request = request.trim().to_owned();
            match parse_rule_fixture_request(&request) {
                RuleFixtureRequest::Minimize(window_id) => {
                    let found = with_rule_fixture_window(window_id, |window| {
                        window.miniaturize(None);
                    });
                    probe_log!("rule_helper=minimize window_id:{window_id} found:{found}");
                }
                RuleFixtureRequest::Restore(window_id) => {
                    let found = with_rule_fixture_window(window_id, |window| {
                        window.deminiaturize(None);
                    });
                    probe_log!("rule_helper=restore window_id:{window_id} found:{found}");
                }
                RuleFixtureRequest::Create(title) => {
                    let marker =
                        MainThreadMarker::new().expect("rule fixture runs on the main thread");
                    let window = unsafe {
                        NSWindow::initWithContentRect_styleMask_backing_defer(
                            NSWindow::alloc(marker),
                            NSRect::new(NSPoint::new(240.0, 280.0), NSSize::new(560.0, 420.0)),
                            NSWindowStyleMask::Titled
                                | NSWindowStyleMask::Closable
                                | NSWindowStyleMask::Miniaturizable
                                | NSWindowStyleMask::Resizable,
                            NSBackingStoreType::Buffered,
                            false,
                        )
                    };
                    window.setTitle(&NSString::from_str(&title));
                    unsafe { window.setReleasedWhenClosed(false) };
                    window.orderFrontRegardless();
                    let window_id = window.windowNumber() as u32;
                    fs::write(&id_path, format!("{window_id}\n"))
                        .expect("write rule fixture window id");
                    probe_log!("rule_helper=created window_id:{window_id} title:{title:?}");
                    let pointer = Retained::into_raw(window) as usize;
                    RULE_FIXTURE_WINDOWS
                        .with(|windows| windows.borrow_mut().push((window_id, pointer)));
                }
            }
        }
        let trigger = trigger_path.clone();
        let id_path = id_path.clone();
        await_rule_window_request(trigger, id_path);
    });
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
    // Second minimize cycle. `_AXUIElementGetWindow` can time out while AppKit
    // is still animating a miniaturized window, which drops that notification;
    // a repeat keeps the `minimized` fact deterministic without weakening it.
    dispatch_after_to_main(Duration::from_millis(3_600), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.miniaturize(None);
    });
    dispatch_after_to_main(Duration::from_millis(4_000), move || {
        let window = unsafe { &*(window_address as *const NSWindow) };
        window.deminiaturize(None);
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
            let window = unsafe { &*(window_address as *const NSWindow) };
            if hidden {
                // Hide the *application*, not just this window. Restore's
                // leave-alone boundary is the application's own hidden state
                // (`LiveWindow::is_hidden` reads `NSRunningApplication`); a
                // window that is merely ordered out is indistinguishable from
                // Spool's own parked window, and restoring it is exactly what
                // the product is supposed to do.
                application.hide(None);
                let _ = fs::write(
                    &status_path,
                    format!("app-hidden visible:{}\n", window.isVisible()),
                );
            } else {
                application.unhide(None);
                window.orderFrontRegardless();
                let _ = fs::write(
                    &status_path,
                    format!("app-shown visible:{}\n", window.isVisible()),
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

/// How long launch registration gets to report the windows it enumerated.
///
/// Successful registrations measured 21-44 ms on this host; the budget only
/// exists for a busy application, not an expected delay.
const LAUNCH_REGISTRATION_TIMEOUT: Duration = Duration::from_secs(3);
/// How long the desktop gets to settle on a Space that can show the helper.
///
/// Launching an application while a fullscreen application owns the active
/// Space makes the system leave that Space; the switch completes on its own,
/// so waiting keeps the case runnable instead of turning its Space fact into a
/// failure.
const LAUNCH_REGISTRATION_SPACE_TIMEOUT: Duration = Duration::from_secs(5);
const LAUNCH_REGISTRATION_SPACE_POLL: Duration = Duration::from_millis(50);

/// Whether `AXWindows` can list the helper's windows on the active Space.
///
/// `AXWindows` is scoped to the active Space (ADR-0034), so a window on another
/// Space is not enumerable — that is a true fact, not a registration miss.
#[derive(Debug, PartialEq, Eq)]
enum LaunchRegistrationScope {
    /// Every helper window is listed on the active Space.
    Observable { active_space: SpaceId },
    /// At least one helper window lives on another Space.
    Elsewhere {
        active_space: SpaceId,
        windows_elsewhere: Vec<(WindowId, Vec<SpaceId>)>,
    },
    /// The Space facts the decision needs could not be read.
    Unreadable { reason: String },
}

fn launch_registration_scope(
    active_space: Option<SpaceId>,
    windows: &[(WindowId, Option<Vec<SpaceId>>)],
) -> LaunchRegistrationScope {
    let Some(active_space) = active_space else {
        return LaunchRegistrationScope::Unreadable {
            reason: "SkyLight reported no active Space".into(),
        };
    };
    let mut windows_elsewhere = Vec::new();
    for (window_id, spaces) in windows {
        let Some(spaces) = spaces else {
            return LaunchRegistrationScope::Unreadable {
                reason: format!(
                    "Space membership for window #{} was unavailable",
                    window_id.0
                ),
            };
        };
        // An empty membership list is not proof the window is elsewhere, the
        // same rule the desktop readers apply; only a readable list without the
        // active Space rules enumeration out.
        if !spaces.is_empty() && !spaces.contains(&active_space) {
            windows_elsewhere.push((*window_id, spaces.clone()));
        }
    }
    if windows_elsewhere.is_empty() {
        LaunchRegistrationScope::Observable { active_space }
    } else {
        LaunchRegistrationScope::Elsewhere {
            active_space,
            windows_elsewhere,
        }
    }
}

fn await_launch_registration_scope(
    desktop: &SystemDesktop,
    windows: &[WindowId],
    timeout: Duration,
) -> Result<LaunchRegistrationScope, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    loop {
        let active_space = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space: {error}")))?;
        let memberships = windows
            .iter()
            .map(|window_id| {
                desktop
                    .spaces_of_window(*window_id)
                    .map(|spaces| (*window_id, spaces))
                    .map_err(|error| {
                        ProbeFailure::Failed(format!(
                            "Space membership for window #{}: {error}",
                            window_id.0
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let scope = launch_registration_scope(active_space, &memberships);
        if !matches!(scope, LaunchRegistrationScope::Elsewhere { .. }) || Instant::now() >= deadline
        {
            return Ok(scope);
        }
        CFRunLoop::run_in_mode(
            unsafe { kCFRunLoopDefaultMode },
            LAUNCH_REGISTRATION_SPACE_POLL.as_secs_f64(),
            false,
        );
    }
}

fn active_space_kind(desktop: &SystemDesktop, space: SpaceId) -> Option<SpaceType> {
    desktop
        .displays()
        .ok()?
        .into_iter()
        .find(|display| display.is_active)?
        .spaces?
        .into_iter()
        .find(|info| info.id == space)
        .map(|info| info.kind)
}

fn describe_windows(windows: &[(WindowId, Vec<SpaceId>)]) -> String {
    windows
        .iter()
        .map(|(window_id, spaces)| {
            let spaces = spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(",");
            format!("#{} in Spaces [{}]", window_id.0, spaces)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe_window_space_reads(desktop: &SystemDesktop, windows: &[WindowId]) -> String {
    windows
        .iter()
        .map(|window_id| match desktop.spaces_of_window(*window_id) {
            Ok(Some(spaces)) => {
                let spaces = spaces
                    .iter()
                    .map(|space| space.0.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("#{} -> [{}]", window_id.0, spaces)
            }
            Ok(None) => format!("#{} -> unavailable", window_id.0),
            Err(error) => format!("#{} -> unreadable({error})", window_id.0),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn helper_window_inventory_count(desktop: &SystemDesktop, pid: ProcessId) -> String {
    match desktop.window_bounds_inventory() {
        Ok(windows) => windows
            .iter()
            .filter(|window| window.pid == pid)
            .count()
            .to_string(),
        Err(error) => format!("unreadable({error})"),
    }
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

    fn window_record(id: u32, pid: i32, layer: spool_domain::WindowLayer) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: Some("SpoolSystemProbe".into()),
            layer,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(10.0, 10.0, 400.0, 300.0)),
        }
    }

    fn live_window(id: u32, pid: i32, title: Option<&str>) -> spool_domain::LiveWindow {
        spool_domain::LiveWindow {
            window: window_record(id, pid, spool_domain::WindowLayer::Normal),
            frame: Some(Rect::new(10.0, 10.0, 400.0, 300.0)),
            title: title.map(str::to_string),
            subrole: None,
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    #[test]
    fn helper_identity_does_not_need_the_ax_generation() {
        let helper = ProcessId(4242);
        let windows = vec![
            window_record(7, 4242, spool_domain::WindowLayer::Normal),
            window_record(8, 4242, spool_domain::WindowLayer::Normal),
        ];
        let window = verify_helper_window_identity(&windows, WindowId(7), helper)
            .expect("the WindowServer record names the helper");
        assert_eq!(window.id, WindowId(7));
        assert_eq!(window.pid, helper);

        let other_process = vec![window_record(7, 9999, spool_domain::WindowLayer::Normal)];
        let message = verify_helper_window_identity(&other_process, WindowId(7), helper)
            .expect_err("another process's record is not the helper");
        assert!(
            matches!(message, ProbeFailure::Failed(ref text) if text.contains("not helper pid")),
            "{message:?}"
        );

        let mut offscreen = window_record(7, 4242, spool_domain::WindowLayer::Normal);
        offscreen.is_on_screen = false;
        let message = verify_helper_window_identity(&[offscreen], WindowId(7), helper)
            .expect_err("an off-screen record cannot prove the surface half");
        assert!(
            matches!(message, ProbeFailure::Failed(ref text) if text.contains("not marked on screen")),
            "{message:?}"
        );
    }

    #[test]
    fn a_snapshot_that_never_published_leaves_the_title_unverified() {
        let verdict = classify_live_window(
            WindowId(7),
            ProcessId(4242),
            Err(
                "window facts stayed unreadable after 40 pumped attempts; last read: \
                 AX window snapshot is warming is unavailable"
                    .into(),
            ),
        );
        assert!(
            matches!(verdict, AxFactVerdict::Unverified(ref reason) if reason.contains("warming")),
            "{verdict:?}"
        );
        let verdict =
            classify_live_window(WindowId(7), ProcessId(4242), Ok(live_window(7, 4242, None)));
        assert!(
            matches!(verdict, AxFactVerdict::Unverified(ref reason) if reason.contains("no AXTitle")),
            "{verdict:?}"
        );
    }

    #[test]
    fn a_published_title_that_contradicts_the_helper_is_a_mismatch() {
        let verdict = classify_live_window(
            WindowId(7),
            ProcessId(4242),
            Ok(live_window(7, 4242, Some("Terminal"))),
        );
        assert!(
            matches!(verdict, AxFactVerdict::Mismatch(ref reason) if reason.contains("helper title mismatch")),
            "{verdict:?}"
        );

        let verdict = classify_live_window(
            WindowId(7),
            ProcessId(4242),
            Ok(live_window(7, 9999, Some("Spool System Probe 1"))),
        );
        assert!(
            matches!(verdict, AxFactVerdict::Mismatch(ref reason) if reason.contains("not helper pid")),
            "{verdict:?}"
        );
    }

    #[test]
    fn the_helper_marker_title_verifies_the_ax_half() {
        let verdict = classify_live_window(
            WindowId(7),
            ProcessId(4242),
            Ok(live_window(7, 4242, Some("Spool System Probe 1"))),
        );
        assert_eq!(
            verdict,
            AxFactVerdict::Verified("Spool System Probe 1".into())
        );
    }

    #[test]
    fn the_tall_restore_helper_is_opt_in_and_slot_drag_relaxes_every_limit() {
        // Default fixture: only the third window carries the 550pt app-clamp
        // minimum `RM-RESTORE-001` needs, and the 900x700 maximum stays.
        assert_eq!(helper_window_limits(1, false), (200.0, 900.0, 700.0));
        assert_eq!(helper_window_limits(2, false), (200.0, 900.0, 700.0));
        assert_eq!(helper_window_limits(3, false), (550.0, 900.0, 700.0));

        // Slot Drag: all three helpers must be Normal in the default chain,
        // whose first Slot is the full visible height and wider than 900pt.
        for index in 1..=3 {
            assert_eq!(
                helper_window_limits(index, true),
                (200.0, SLOT_DRAG_MAX_SIZE, SLOT_DRAG_MAX_SIZE)
            );
        }
        const {
            assert!(
                SLOT_DRAG_MAX_SIZE >= 1179.0,
                "the Slot Drag maximum must exceed the first Slot's width"
            );
            assert!(
                SLOT_DRAG_MAX_SIZE >= 993.0,
                "the Slot Drag maximum must exceed the first Slot's height"
            );
        }
    }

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

    #[test]
    fn native_pass_through_overlay_detector_ignores_normal_windows_and_other_pids() {
        use spool_domain::WindowLayer;

        let daemon = spool_domain::ProcessId(4242);
        let overlay_rect = Rect::new(100.0, 100.0, 40.0, 40.0);
        let window = |id, pid, layer, bounds| spool_domain::Window {
            id: WindowId(id),
            pid: spool_domain::ProcessId(pid),
            app_name: None,
            layer,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(bounds),
        };
        let windows = vec![
            window(1, 4242, WindowLayer::Normal, overlay_rect),
            window(2, 9999, WindowLayer::Floating, overlay_rect),
            window(
                3,
                4242,
                WindowLayer::Floating,
                Rect::new(500.0, 500.0, 10.0, 10.0),
            ),
            window(4, 4242, WindowLayer::Floating, overlay_rect),
        ];

        assert_eq!(
            interaction_probes::daemon_overlays_at(&windows, daemon, Point::new(120.0, 120.0)),
            vec![WindowId(4)],
            "only a daemon-owned, on-screen, non-normal window containing the point is an overlay"
        );
    }

    #[test]
    fn launch_registration_scope_accepts_windows_listed_on_the_active_space() {
        let scope = launch_registration_scope(
            Some(SpaceId(1)),
            &[
                (WindowId(7), Some(vec![SpaceId(1)])),
                (WindowId(8), Some(vec![SpaceId(1), SpaceId(2)])),
            ],
        );
        assert_eq!(
            scope,
            LaunchRegistrationScope::Observable {
                active_space: SpaceId(1)
            }
        );
    }

    #[test]
    fn launch_registration_scope_names_windows_that_live_on_another_space() {
        // The RM-EVT-001 failure: a helper launched while a fullscreen Space is
        // active keeps its windows on the user desktop, and `AXWindows` only
        // enumerates the active Space (ADR-0034).
        let scope = launch_registration_scope(
            Some(SpaceId(6162)),
            &[
                (WindowId(7), Some(vec![SpaceId(1)])),
                (WindowId(8), Some(vec![SpaceId(1)])),
            ],
        );
        assert_eq!(
            scope,
            LaunchRegistrationScope::Elsewhere {
                active_space: SpaceId(6162),
                windows_elsewhere: vec![
                    (WindowId(7), vec![SpaceId(1)]),
                    (WindowId(8), vec![SpaceId(1)]),
                ],
            }
        );
    }

    #[test]
    fn launch_registration_scope_does_not_read_empty_membership_as_elsewhere() {
        // An empty list is not proof the window is elsewhere; the desktop
        // readers apply the same rule before reporting a Space mismatch.
        let scope = launch_registration_scope(Some(SpaceId(1)), &[(WindowId(7), Some(Vec::new()))]);
        assert_eq!(
            scope,
            LaunchRegistrationScope::Observable {
                active_space: SpaceId(1)
            }
        );
    }

    #[test]
    fn launch_registration_scope_is_unreadable_without_the_facts_it_needs() {
        assert_eq!(
            launch_registration_scope(None, &[(WindowId(7), Some(vec![SpaceId(1)]))]),
            LaunchRegistrationScope::Unreadable {
                reason: "SkyLight reported no active Space".into()
            }
        );
        match launch_registration_scope(Some(SpaceId(1)), &[(WindowId(7), None)]) {
            LaunchRegistrationScope::Unreadable { reason } => {
                assert!(reason.contains("#7"), "{reason}");
            }
            other => panic!("expected Unreadable, got {other:?}"),
        }
    }

    #[test]
    fn launch_registration_scope_message_lists_each_window_and_its_spaces() {
        assert_eq!(
            describe_windows(&[
                (WindowId(7), vec![SpaceId(1)]),
                (WindowId(8), vec![SpaceId(1), SpaceId(3987)]),
            ]),
            "#7 in Spaces [1], #8 in Spaces [1,3987]"
        );
    }
}
