//! Pure window/application action commands (`CloseWindow`, `QuitApp`,
//! `Fullscreen`, `Minimize`) and global tiling toggle (`ToggleTiling`) for
//! [`CoreMachine`].
//!
//! No platform fallback chains, button presses, or original-frame restoration
//! mechanics live here: those belong strictly below the semantic boundary.

use super::{
    CommandOutcome, CommandRejection, CoreMachine, Effect, FocusSnapshot, FullscreenAction,
    Notification,
};
use crate::SpaceId;

const NOTIFY_TILING_ON: &str = "TILING ON";
const NOTIFY_TILING_OFF: &str = "TILING OFF";
pub(super) const NOTIFY_NO_FOCUSED_WINDOW: &str = "No focused window";
const NOTIFY_NO_ACTIVE_APP: &str = "No active app to quit";
const NOTIFY_PROTECTED_APP: &str = "Protected app cannot be quit";

impl CoreMachine {
    pub(super) fn cmd_toggle_tiling(&mut self) -> (CommandOutcome, Vec<Effect>) {
        let mut effects = Vec::new();
        if self.tiling_enabled {
            self.tiling_enabled = false;
            let max_spaces: Vec<SpaceId> = self
                .spaces
                .iter()
                .filter_map(|(&space, state)| state.maximized.is_some().then_some(space))
                .collect();
            for space in max_spaces {
                effects.extend(self.exit_maximize_in_space(space));
            }
            effects.push(Effect::Notify(Notification::info(NOTIFY_TILING_OFF)));
        } else {
            self.tiling_enabled = true;
            if let Some(space) = self.active_space {
                effects.extend(self.layout_effects_for_space(space));
            }
            effects.push(Effect::Notify(Notification::info(NOTIFY_TILING_ON)));
        }
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_close_window(&self, focus: &FocusSnapshot) -> (CommandOutcome, Vec<Effect>) {
        let Some(id) = focus.window else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                vec![Effect::Notify(Notification::warning(
                    NOTIFY_NO_FOCUSED_WINDOW,
                ))],
            );
        };
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::Close { id }],
        )
    }

    pub(super) fn cmd_quit_app(&self, focus: &FocusSnapshot) -> (CommandOutcome, Vec<Effect>) {
        let Some(pid) = focus.frontmost_pid else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFrontmostApp),
                vec![Effect::Notify(Notification::warning(NOTIFY_NO_ACTIVE_APP))],
            );
        };
        if self.is_protected_application(focus) {
            return (
                CommandOutcome::Rejected(CommandRejection::Protected),
                vec![Effect::Notify(Notification::warning(NOTIFY_PROTECTED_APP))],
            );
        }
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::QuitApp { pid }],
        )
    }

    pub(super) fn cmd_fullscreen(
        &self,
        action: FullscreenAction,
        focus: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(id) = focus.window else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                vec![Effect::Notify(Notification::warning(
                    NOTIFY_NO_FOCUSED_WINDOW,
                ))],
            );
        };
        let is_full_screen = focus
            .focused_is_full_screen
            .unwrap_or_else(|| self.windows.get(&id).is_some_and(|win| win.is_full_screen));
        let enter = match action {
            FullscreenAction::Enter => {
                if is_full_screen {
                    return (
                        CommandOutcome::Rejected(CommandRejection::AlreadyInState),
                        Vec::new(),
                    );
                }
                true
            }
            FullscreenAction::Exit => {
                if !is_full_screen {
                    return (
                        CommandOutcome::Rejected(CommandRejection::AlreadyInState),
                        Vec::new(),
                    );
                }
                false
            }
            FullscreenAction::Toggle => !is_full_screen,
        };
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::Fullscreen { id, enter }],
        )
    }

    pub(super) fn cmd_minimize(&self, focus: &FocusSnapshot) -> (CommandOutcome, Vec<Effect>) {
        let Some(id) = focus.window else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                vec![Effect::Notify(Notification::warning(
                    NOTIFY_NO_FOCUSED_WINDOW,
                ))],
            );
        };
        if self.windows.get(&id).is_some_and(|win| win.is_minimized) {
            return (
                CommandOutcome::Rejected(CommandRejection::AlreadyInState),
                Vec::new(),
            );
        }
        (
            CommandOutcome::Applied { changed: true },
            vec![Effect::Minimize { id }],
        )
    }

    fn is_protected_application(&self, focus: &FocusSnapshot) -> bool {
        if let (Some(protected), Some(pid)) = (self.protected_pid, focus.frontmost_pid)
            && pid == protected
        {
            return true;
        }
        if let Some(bundle) = focus
            .frontmost_bundle_id
            .as_deref()
            .map(str::to_ascii_lowercase)
            && (bundle == "com.apple.finder" || bundle.contains("slat"))
        {
            return true;
        }
        focus
            .frontmost_executable_name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().contains("slat"))
    }
}
