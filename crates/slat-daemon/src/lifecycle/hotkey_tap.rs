use super::logging::log_event;
use crate::assembly::PlatformAssembly;
use serde_json::json;
use slat_platform_api::HotkeyStartReport;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How often the daemon re-attempts a global-hotkey tap that could not be
/// created at boot, until the process gains the missing trust.
pub(crate) const HOTKEY_TAP_RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// Tracks the daemon-side retries of a global-hotkey tap that failed to start.
pub(crate) struct HotkeyTapRetry {
    last_attempt: Option<Instant>,
    recovered_logged: bool,
}

impl HotkeyTapRetry {
    pub(crate) fn new() -> Self {
        Self {
            last_attempt: None,
            recovered_logged: false,
        }
    }

    /// Whether another tap attempt is due now: never for a created tap, at
    /// most once per retry interval otherwise. The first degraded observation
    /// is immediate, so a grant that arrives seconds after boot is picked up
    /// without waiting a full interval.
    pub(crate) fn due(&mut self, report: &HotkeyStartReport, now: Instant) -> bool {
        if report.tap_created {
            return false;
        }
        let due = match self.last_attempt {
            None => true,
            Some(last) => now.duration_since(last) >= HOTKEY_TAP_RETRY_INTERVAL,
        };
        if due {
            self.last_attempt = Some(now);
        }
        due
    }
}

/// Re-create the global-hotkey tap when the boot-time attempt failed.
///
/// A daemon whose `CGEventTapCreate` failed keeps running with only the local
/// monitor: no global chord is ever intercepted, and the foreground
/// application receives the characters the bindings were supposed to swallow.
/// When the process gains the missing Accessibility grant while running (the
/// user flips the switch in System Settings), the tap can be created without
/// restarting the daemon; the recovery is logged once so the log records the
/// transition instead of every retry.
pub(crate) fn maybe_recover_hotkey_tap<A: PlatformAssembly>(
    assembly: &A,
    hotkeys: &Rc<RefCell<A::Hotkeys>>,
    retry: &mut HotkeyTapRetry,
    log_path: &Path,
    version: &str,
) {
    let report = assembly.hotkey_start_report(&hotkeys.borrow());
    if !retry.due(&report, Instant::now()) {
        return;
    }
    let report = assembly.ensure_hotkey_session_tap(&mut hotkeys.borrow_mut());
    if report.tap_created && !retry.recovered_logged {
        retry.recovered_logged = true;
        log_event(
            log_path,
            version,
            "hotkey_tap_recovered",
            json!({
                "tapCreated": report.tap_created,
                "localMonitorActive": report.local_monitor_active,
            }),
        );
    }
}

/// Decide whether a matched hotkey is consumed, given what the engine could
/// report about the conditional actions (`Maximize`, the native fullscreen
/// actions, `CloseWindow` and `QuitApp`) eligibility.
///
/// Every other action is consumed unconditionally. A conditional action is
/// consumed unless the engine positively said the live focus is ineligible;
/// `None` (the engine was already mutably borrowed by another main-thread
/// callback) also consumes, because leaking the press to the app underneath is
/// worse than reusing the previous eligibility answer. A Space switch now
/// pumps the main run loop, so that engaged-engine case is reachable and must
/// not panic or drop the hotkey.
pub(crate) fn hotkey_consume_decision(
    action: slat_platform_api::legacy::HotkeyAction,
    eligibility: Option<bool>,
) -> bool {
    match action {
        slat_platform_api::legacy::HotkeyAction::Maximize
        | slat_platform_api::legacy::HotkeyAction::EnterFullscreen
        | slat_platform_api::legacy::HotkeyAction::ExitFullscreen
        | slat_platform_api::legacy::HotkeyAction::ToggleFullscreen
        | slat_platform_api::legacy::HotkeyAction::CloseWindow
        | slat_platform_api::legacy::HotkeyAction::QuitApp => eligibility.unwrap_or(true),
        _ => true,
    }
}
