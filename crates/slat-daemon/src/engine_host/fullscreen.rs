//! Native fullscreen commands for the current system-focused window.
//!
//! Fullscreen is a system window action owned by macOS, not by the tiling
//! layout: these commands run even when tiling is off or Stage Manager pauses
//! layout, and they never touch a Space's Monocle flag.
use slat_platform_api::legacy::KnownSpacesExt;

use super::*;
use slat_platform_api::legacy::LayoutMemoryExt;
use slat_platform_api::legacy::{FullscreenOutcome, LiveWindow, SurfaceId};

fn result(outcome: FullscreenOutcome) -> EngineCommandResult {
    EngineCommandResult::Fullscreen { outcome }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(crate) fn execute_enter_fullscreen(&mut self) -> EngineCommandResult {
        self.with_focused_live_window(|host, live| {
            if host.live_is_fullscreen(&live) {
                result(FullscreenOutcome::AlreadyFullscreen)
            } else {
                host.enter_fullscreen_when_not_fullscreen(&live)
            }
        })
    }

    pub(crate) fn execute_exit_fullscreen(&mut self) -> EngineCommandResult {
        self.with_focused_live_window(|host, live| {
            if !host.live_is_fullscreen(&live) {
                result(FullscreenOutcome::NotFullscreen)
            } else {
                host.exit_fullscreen_when_fullscreen(&live)
            }
        })
    }

    pub(crate) fn execute_toggle_fullscreen(&mut self) -> EngineCommandResult {
        self.with_focused_live_window(|host, live| {
            if host.live_is_fullscreen(&live) {
                host.exit_fullscreen_when_fullscreen(&live)
            } else {
                host.enter_fullscreen_when_not_fullscreen(&live)
            }
        })
    }

    /// Resolve the focused window from a live system read, gated only by
    /// desktop I/O. A missing focus is an outcome; an unreadable read is
    /// diagnosed before it becomes `NoFocusedWindow`.
    fn with_focused_live_window(
        &mut self,
        run: impl FnOnce(&mut Self, LiveWindow) -> EngineCommandResult,
    ) -> EngineCommandResult {
        if !self.desktop_io_enabled {
            return result(FullscreenOutcome::Unsupported);
        }
        match self.desktop.focused_window_now() {
            Ok(Some(live)) => run(self, live),
            Ok(None) => result(FullscreenOutcome::NoFocusedWindow),
            Err(error) => {
                self.report_error("fullscreen focus unreadable", error.to_string());
                result(FullscreenOutcome::NoFocusedWindow)
            }
        }
    }

    /// Enter fullscreen for a live window already known not to be fullscreen.
    /// A parked/stand-in window is revealed and activated first.
    fn enter_fullscreen_when_not_fullscreen(&mut self, live: &LiveWindow) -> EngineCommandResult {
        let surface = live.id();
        if let Some(logical) = self.identity.logical_id_for_surface(surface)
            && self.window_needs_reveal(logical)
            && let Err(error) = self.reveal_window_first(logical, surface)
        {
            self.report_error("fullscreen reveal failed", error.to_string());
            return result(FullscreenOutcome::Unsupported);
        }
        if self.writer.enter_fullscreen(surface).is_ok() {
            return result(FullscreenOutcome::Entered);
        }
        self.finish_fullscreen_after_write_failure(surface, true)
    }

    /// Exit fullscreen for a live window already known to be fullscreen.
    fn exit_fullscreen_when_fullscreen(&mut self, live: &LiveWindow) -> EngineCommandResult {
        let surface = live.id();
        if self.writer.exit_fullscreen(surface).is_ok() {
            return result(FullscreenOutcome::Exited);
        }
        self.finish_fullscreen_after_write_failure(surface, false)
    }

    /// After a refused attribute write, confirm the current state with a
    /// direct read. Only a confirmed opposite state may press the title-bar
    /// button; a state already matching the target is success without a press.
    fn finish_fullscreen_after_write_failure(
        &mut self,
        surface: SurfaceId,
        target: bool,
    ) -> EngineCommandResult {
        let confirmed = match self.desktop.control_state(surface) {
            Ok(Some(state)) => Some(state.is_full_screen),
            Ok(None) => None,
            Err(error) => {
                self.report_error("fullscreen state unreadable", error.to_string());
                return result(FullscreenOutcome::Unsupported);
            }
        };
        let Some(state) = confirmed else {
            self.report_error(
                "fullscreen state unconfirmed",
                "the window control state is unavailable".into(),
            );
            return result(FullscreenOutcome::Unsupported);
        };
        let outcome = if target {
            FullscreenOutcome::Entered
        } else {
            FullscreenOutcome::Exited
        };
        if state == target {
            return result(outcome);
        }
        match self.writer.press_fullscreen_button(surface) {
            Ok(()) => result(outcome),
            Err(error) => {
                self.report_error("fullscreen button fallback failed", error.to_string());
                result(FullscreenOutcome::Unsupported)
            }
        }
    }

    /// A live fullscreen fact is the primary source; a direct control-state
    /// read resolves the case where the cached live record still says false.
    fn live_is_fullscreen(&self, live: &LiveWindow) -> bool {
        live.is_full_screen
            || matches!(
                self.desktop.control_state(live.id()),
                Ok(Some(state)) if state.is_full_screen
            )
    }

    pub(super) fn window_needs_reveal(&self, logical: LogicalWindowId) -> bool {
        self.spaces.parked_window_ids().contains(&logical)
            || self.spaces.known_spaces().into_iter().any(|space| {
                self.spaces
                    .layout_memory_for_space(space)
                    .is_some_and(|memory| memory.has_standin_proxy(logical))
            })
    }

    /// Reveal-first: when a stand-in is presented, unpark the real window
    /// under it and activate it, reusing the stand-in green control's chain.
    pub(super) fn reveal_window_first(
        &mut self,
        logical: LogicalWindowId,
        surface: SurfaceId,
    ) -> Result<(), WindowWriteError> {
        self.forget_frame_animation(surface);
        if let Some(presented) = self.standins.presented(logical) {
            let rect = presented.rect;
            let target = presented
                .snapshot_target
                .map(|target| standins::centered_reveal(rect, target.best_capture_size))
                .unwrap_or(rect);
            self.writer
                .write(surface, WriteIntent::unpark_interactive(target))?;
        }
        self.writer.activate(surface)
    }
}
