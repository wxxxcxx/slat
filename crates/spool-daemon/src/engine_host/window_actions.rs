//! Close-window and quit-application actions for the live system focus.
//!
//! Both are system actions, not layout commands: they run even when tiling is
//! off or Stage Manager pauses layout, and they read the system fresh instead
//! of consulting the tiling tree.

use super::*;
use spool_domain::{CloseWindowOutcome, QuitAppOutcome};

fn close_result(outcome: CloseWindowOutcome) -> EngineCommandResult {
    EngineCommandResult::CloseWindow { outcome }
}

fn quit_result(outcome: QuitAppOutcome) -> EngineCommandResult {
    EngineCommandResult::QuitApp { outcome }
}

/// Whether `quitApp` must refuse to terminate the frontmost application.
/// Finder and Spool itself (the daemon by pid, the app by bundle id) are
/// protected; the comparison is case-insensitive because bundle ids are.
fn quit_app_protected(pid: i32, bundle_identifier: Option<&str>) -> bool {
    if pid == std::process::id() as i32 {
        return true;
    }
    let Some(identifier) = bundle_identifier else {
        return false;
    };
    let lower = identifier.to_ascii_lowercase();
    lower == "com.apple.finder" || lower.contains("spool")
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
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
        if quit_app_protected(frontmost.pid, frontmost.bundle_identifier.as_deref()) {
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
