//! Close-window and quit-application actions for the live system focus.
//!
//! Both are system actions, not layout commands: they run even when tiling is
//! off or Stage Manager pauses layout, and they read the system fresh instead
//! of consulting the tiling tree.

use super::*;
use slat_platform_api::legacy::{CloseWindowOutcome, QuitAppOutcome};

fn close_result(outcome: CloseWindowOutcome) -> EngineCommandResult {
    EngineCommandResult::CloseWindow { outcome }
}

fn quit_result(outcome: QuitAppOutcome) -> EngineCommandResult {
    EngineCommandResult::QuitApp { outcome }
}

/// Whether `quitApp` must refuse to terminate the frontmost application.
/// Finder and Slat itself (the daemon by pid, SlatApp by bundle id or bare
/// executable name) are protected; comparison is case-insensitive.
fn quit_app_protected(application: &slat_platform_api::legacy::FrontmostApplication) -> bool {
    if application.pid == std::process::id() as i32 {
        return true;
    }
    let bundle = application
        .bundle_identifier
        .as_deref()
        .map(str::to_ascii_lowercase);
    if let Some(identifier) = bundle
        && (identifier == "com.apple.finder" || identifier.contains("slat"))
    {
        return true;
    }
    application
        .executable_name
        .as_deref()
        .is_some_and(|name| name.to_ascii_lowercase().contains("slat"))
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn execute_close_window(&mut self) -> EngineCommandResult {
        if !self.desktop_io_enabled {
            return close_result(CloseWindowOutcome::Unsupported);
        }
        let live = match self.desktop.focused_window_now() {
            Ok(Some(live)) => live,
            Ok(None) => return close_result(CloseWindowOutcome::NoFocusedWindow),
            Err(error) => {
                self.report_error("close window focus unreadable", error.to_string());
                return close_result(CloseWindowOutcome::NoFocusedWindow);
            }
        };
        let surface = live.id();
        if let Some(logical) = self.identity.logical_id_for_surface(surface)
            && self.window_needs_reveal(logical)
            && let Err(error) = self.reveal_window_first(logical, surface)
        {
            self.report_error("close window reveal failed", error.to_string());
            return close_result(CloseWindowOutcome::Unsupported);
        }
        match self.writer.close(surface) {
            Ok(()) => close_result(CloseWindowOutcome::Closed),
            Err(error) => {
                self.report_error("close window failed", error.to_string());
                close_result(CloseWindowOutcome::Unsupported)
            }
        }
    }

    pub(crate) fn execute_quit_app(&mut self) -> EngineCommandResult {
        if !self.desktop_io_enabled {
            return quit_result(QuitAppOutcome::Unsupported);
        }
        let frontmost = match self.desktop.frontmost_application() {
            Ok(Some(application)) => application,
            Ok(None) => return quit_result(QuitAppOutcome::NoFrontmostApp),
            Err(error) => {
                self.report_error("frontmost application unreadable", error.to_string());
                return quit_result(QuitAppOutcome::NoFrontmostApp);
            }
        };
        if quit_app_protected(&frontmost) {
            return quit_result(QuitAppOutcome::Protected);
        }
        match self.writer.terminate_application(frontmost.pid) {
            Ok(()) => quit_result(QuitAppOutcome::Terminated),
            Err(error) => {
                self.report_error("quit application failed", error.to_string());
                quit_result(QuitAppOutcome::Unsupported)
            }
        }
    }
}
