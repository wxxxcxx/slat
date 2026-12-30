//! Pure dual-entry window-management state machine skeleton.
//!
//! No IO, no clock, no retries, no pixel tracking, no `WindowLimits`, and no
//! platform failure enums may enter this module (ADR-0048).

use super::{
    CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreEvent, DisplayTopology, Effect,
    WindowFacts,
};
use crate::{DisplayId, LogicalWindowId, SpaceId};
use std::collections::BTreeMap;

/// Pure window-management state machine exposing the semantic dual-entry
/// protocol (`handle_event` and `handle_command`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoreMachine {
    tiling_enabled: bool,
    displays: Vec<DisplayTopology>,
    active_display: Option<DisplayId>,
    visible_spaces: Vec<SpaceId>,
    active_space: Option<SpaceId>,
    windows: BTreeMap<LogicalWindowId, WindowFacts>,
}

impl Default for CoreMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreMachine {
    /// Create a fresh core state machine with tiling enabled.
    pub fn new() -> Self {
        Self {
            tiling_enabled: true,
            displays: Vec::new(),
            active_display: None,
            visible_spaces: Vec::new(),
            active_space: None,
            windows: BTreeMap::new(),
        }
    }

    pub const fn is_tiling_enabled(&self) -> bool {
        self.tiling_enabled
    }

    pub fn active_space(&self) -> Option<SpaceId> {
        self.active_space
    }

    pub fn active_display(&self) -> Option<&DisplayId> {
        self.active_display.as_ref()
    }

    pub fn visible_spaces(&self) -> &[SpaceId] {
        &self.visible_spaces
    }

    pub fn displays(&self) -> &[DisplayTopology] {
        &self.displays
    }

    pub fn window_facts(&self, id: LogicalWindowId) -> Option<&WindowFacts> {
        self.windows.get(&id)
    }

    /// Asynchronous system-fact entry point.
    ///
    /// Consumes a platform-guaranteed [`CoreEvent`] and returns declarative
    /// [`Effect`]s without IO, clocks, or error enums.
    pub fn handle_event(&mut self, event: CoreEvent) -> Vec<Effect> {
        match event {
            CoreEvent::WindowAppeared { facts } | CoreEvent::WindowFactsChanged { facts } => {
                self.windows.insert(facts.id, facts);
                Vec::new()
            }
            CoreEvent::WindowClosed { id } => {
                self.windows.remove(&id);
                Vec::new()
            }
            CoreEvent::FocusChanged { focused: _ } => Vec::new(),
            CoreEvent::TopologyChanged {
                displays,
                active_display,
            } => {
                self.displays = displays;
                self.active_display = active_display;
                Vec::new()
            }
            CoreEvent::VisibleSpacesChanged {
                visible_spaces,
                active_space,
            } => {
                self.visible_spaces = visible_spaces;
                self.active_space = active_space;
                Vec::new()
            }
        }
    }

    /// Synchronous command entry point for hotkeys, gesture convergence, and
    /// IPC/CLI commands.
    ///
    /// Returns a structured [`CommandOutcome`] alongside any emitted
    /// [`Effect`]s. Commands requiring a focused window fail closed when
    /// `command.focus.window` is `None`.
    pub fn handle_command(&mut self, command: CoreCommand) -> (CommandOutcome, Vec<Effect>) {
        if matches!(command.kind, CommandKind::ToggleTiling) {
            self.tiling_enabled = !self.tiling_enabled;
            return (CommandOutcome::Applied { changed: true }, Vec::new());
        }

        if !self.tiling_enabled && command.kind.requires_tiling_enabled() {
            return (
                CommandOutcome::Rejected(CommandRejection::Disabled),
                Vec::new(),
            );
        }

        if command.kind.requires_focused_window() && command.focus.window.is_none() {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        }

        (
            CommandOutcome::Rejected(CommandRejection::NotImplemented),
            Vec::new(),
        )
    }
}
