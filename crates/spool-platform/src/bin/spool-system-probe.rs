// Diagnostic probe harness: this binary exists to run real-machine checks and
// report failures loudly (panic / non-zero exit). Its stdout/stderr IS its
// output, and probe helpers unwrap fixtures freely; the strict tiers apply to
// product crates, not to this harness.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::print_stdout, clippy::print_stderr)]
pub(crate) use block2::RcBlock;
pub(crate) use dispatch2::{_dispatch_source_type_signal, DispatchRetained, DispatchSource};
pub(crate) use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
pub(crate) use objc2_app_kit::NSRunningApplication;
pub(crate) use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSBackingStoreType, NSEventMask, NSNormalWindowLevel, NSWindow, NSWindowAnimationBehavior,
    NSWindowStyleMask, NSWorkspace,
};
pub(crate) use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopTimer, CFRunLoopTimerContext,
    CGPoint, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
};
pub(crate) use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType, CGMouseButton,
};
pub(crate) use objc2_foundation::{
    NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize, NSString,
};
pub(crate) use spool_domain::{
    BackdropPresentationSpec, BackdropPresenting, BackdropState, Capture, DiagnosticEvent,
    DiagnosticsReporting, DisplayAndSpaceReading, DisplayId, EngineCommand, EngineCommandResult,
    EngineFacts, FloatingGeometry, FocusDirection, FocusOwner, GeometryOutcome, HotkeyAction,
    KeyBinding, KeyChord, KnownSpaces, LayoutConfig, LayoutPadding, LogicalWindowId,
    PermissionReading, Point, PointerEvent, PointerEventObserving, PointerOrigin, PointerReading,
    ProcessId, ReadError, Rect, RestoreService, SpaceId, SpaceSwitchOutcome, SpaceSwitching,
    SpaceType, StandInContent, StandInPresentationSpec, StandInPresenter, SystemEvent,
    SystemEventObserving, Window, WindowFactChange, WindowFilterOptions, WindowId, WindowObserving,
    WindowReading, WindowSpaceMoving, WindowTileState, WindowWriting, WriteIntent,
    evaluate_window_state, frame_is_visible, is_offscreen,
};
pub(crate) use spool_platform::{
    GlobalHotkeyManager, ModifierSnapshot, SystemCapture, SystemDesktop, SystemEventSources,
    SystemPointerInput, SystemStandInPresenter, SystemUnderlay, SystemWindowObserver,
    SystemWindowWriter, dispatch_after_to_main,
};
pub(crate) use std::cell::RefCell;
pub(crate) use std::collections::BTreeSet;
pub(crate) use std::ffi::c_void;
pub(crate) use std::fmt;
pub(crate) use std::fs;
pub(crate) use std::io::{Read, Write};
pub(crate) use std::os::unix::net::UnixStream;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::process::{Child, Command, Stdio};
pub(crate) use std::ptr::NonNull;
pub(crate) use std::rc::Rc;
pub(crate) use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
pub(crate) use std::sync::{Arc, Mutex};
pub(crate) use std::thread;
pub(crate) use std::time::{Duration, Instant};

pub(crate) const WINDOW_MARKER: &str = "Spool System Probe";
pub(crate) const MIN_SIZE: f64 = 320.0;
pub(crate) const MAX_SIZE: f64 = 900.0;
/// Default height bound of the first two AppKit helper windows.
pub(crate) const MIN_HELPER_HEIGHT: f64 = 200.0;
/// The third default helper window models a real application that refuses to
/// shrink below 550pt. `RM-RESTORE-001` needs that minimum so its offscreen
/// restore is system-clamped and must still count as visible.
pub(crate) const TALL_HELPER_MIN_HEIGHT: f64 = 550.0;
/// Default height bound that makes the first Slot of the three-Slot Window
/// Chain `Centered`; `RM-WRITE-001` asserts it through the first helper.
pub(crate) const HELPER_MAX_HEIGHT: f64 = 700.0;
/// `--slot-drag-fixture` removes the maximum: the first Slot spans the full
/// visible height (about 993pt on a 1080p display) and is wider than 900pt, so
/// the default maximum would center that helper instead of tiling it, and the
/// focused Slot would no longer contain its Slot Drag Handle.
pub(crate) const SLOT_DRAG_MAX_SIZE: f64 = 10_000.0;
pub(crate) const EVIDENCE_DIR_ENV: &str = "SPOOL_SYSTEM_PROBE_EVIDENCE_DIR";

/// Transitional 1:1 bridge for probe call sites until Ticket 02 lands.
pub(crate) fn as_logical(id: WindowId) -> LogicalWindowId {
    LogicalWindowId(u64::from(id.0))
}

/// Transitional 1:1 bridge for probe call sites until Ticket 02 lands.
pub(crate) fn as_surface(id: LogicalWindowId) -> WindowId {
    WindowId(u32::try_from(id.0).unwrap_or(u32::MAX))
}

pub(crate) static JSON_OUTPUT: AtomicBool = AtomicBool::new(false);

macro_rules! probe_log {
    ($($arg:tt)*) => {
        log_probe_line(format_args!($($arg)*))
    };
}

pub(crate) fn log_probe_line(args: fmt::Arguments<'_>) {
    if JSON_OUTPUT.load(Ordering::Relaxed) {
        eprintln!("{args}");
    } else {
        println!("{args}");
    }
}

pub(crate) fn json_string(value: &str) -> String {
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

pub(crate) fn emit_probe_event(event: &str) {
    if JSON_OUTPUT.load(Ordering::Relaxed) {
        println!("{event}");
    }
}

#[path = "spool_system_probe/capture_and_standin.rs"]
mod capture_and_standin;
#[path = "spool_system_probe/case_dispatch.rs"]
mod case_dispatch;
#[path = "spool_system_probe/cli.rs"]
mod cli;
#[path = "spool_system_probe/desktop_surface.rs"]
mod desktop_surface;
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
#[path = "spool_system_probe/launch_and_io.rs"]
mod launch_and_io;
#[path = "spool_system_probe/legacy_runner.rs"]
mod legacy_runner;
#[path = "spool_system_probe/probe_support.rs"]
mod probe_support;
#[path = "spool_system_probe/reconcile/mod.rs"]
mod reconcile;
#[path = "spool_system_probe/restore/mod.rs"]
mod restore_probes;
#[path = "spool_system_probe/rules/mod.rs"]
mod rules;
#[path = "spool_system_probe/space_and_report.rs"]
mod space_and_report;
#[path = "spool_system_probe/space_animation/mod.rs"]
mod space_animation_probes;
#[path = "spool_system_probe/split_space_move/mod.rs"]
mod split_space_move_probes;
#[path = "spool_system_probe/window_and_space_probes.rs"]
mod window_and_space_probes;
#[path = "spool_system_probe/window_helper.rs"]
mod window_helper;
#[path = "spool_system_probe/window_writes.rs"]
mod window_writes;

#[cfg(test)]
#[path = "spool_system_probe/probe_tests.rs"]
mod tests;

pub(crate) use capture_and_standin::*;
pub(crate) use case_dispatch::*;
pub(crate) use cli::*;
pub(crate) use desktop_surface::*;
pub(crate) use display_migration::{
    probe_container_display_move, probe_floating_display_move_rejection,
};
pub(crate) use engine_loop::probe_engine_loop_diagnostics;
pub(crate) use focus_display_probes::probe_focus_display;
pub(crate) use focus_floating_probes::{
    assert_eq_rect, container_geometry_for, live_frame, observed_frame, observed_window,
    probe_floating, probe_focus, probe_space, read_live_ax_facts_settled,
    read_live_ax_limits_settled, read_live_window_fact, read_on_screen_windows,
    read_windows_settled, request_write_until_applied, retry_ax_action, wait_for_live_fact,
    wait_for_live_frame, wait_for_settled_live_frame, windows_under_point_in_order,
};
pub(crate) use hotkey_probes::probe_global_hotkeys;
pub(crate) use interaction_probes::{
    center, fact_kind, post_mouse_pair_async, probe_interactive_latency, probe_mouse_monitors,
    probe_native_input_pass_through, probe_slot_drag_swap, probe_split_handle_profile_lifecycle,
    pump_main_loop, retry_settled, verify_overlay_slot_contract, verify_split_divider_contract,
    verify_underlay_contract,
};
pub(crate) use launch_and_io::*;
pub(crate) use legacy_runner::run_probe;
pub(crate) use probe_support::*;
pub(crate) use reconcile::probe_manual_reconcile;
pub(crate) use restore_probes::{
    ProbeDiagnostics, probe_restore_skip_boundaries, probe_shutdown_restore_paths,
};
pub(crate) use rules::{
    ProbeSpacePrep, prepare_probe_space, probe_window_rule_adopt_existing,
    probe_window_rule_disabled, probe_window_rule_ignore, probe_window_rule_undo,
    probe_window_rules, restore_probe_space,
};
pub(crate) use space_and_report::*;
pub(crate) use split_space_move_probes::probe_window_chain_space_move;
pub(crate) use window_and_space_probes::*;
pub(crate) use window_helper::*;
pub(crate) use window_writes::*;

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
