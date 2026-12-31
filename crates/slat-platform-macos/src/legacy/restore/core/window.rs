use super::super::diagnostics::{report_window_error, report_window_failure};
use super::super::geometry::centered;
use super::super::parallel::RestoreDeadline;
use super::super::types::{RESTORE_ATTEMPTS, RESTORE_SETTLE, RESTORE_SIZE};
use super::inventory::{ScreenAreas, SpaceScope};
use crate::legacy::{
    DiagnosticsReporting, DisplayAndSpaceReading, LiveWindow, LogicalWindowId, WindowReading,
    WindowWriting,
};
use std::collections::BTreeSet;
use std::time::Duration;

/// The per-window work shared by [`super::super::RestoreService`] and
/// [`super::super::ParallelRestoreService`]: reads, Space scoping, the write
/// protocol and the landing verdict. Only the scheduling above it differs.
pub(in crate::legacy::restore) struct RestoreCore<'a> {
    pub(in crate::legacy::restore) desktop: &'a dyn WindowReading,
    pub(in crate::legacy::restore) displays: &'a dyn DisplayAndSpaceReading,
    pub(in crate::legacy::restore) writer: &'a dyn WindowWriting,
    pub(in crate::legacy::restore) attempts: usize,
    pub(in crate::legacy::restore) settle: Duration,
}

impl<'a> RestoreCore<'a> {
    pub(in crate::legacy::restore) fn new(
        desktop: &'a dyn WindowReading,
        displays: &'a dyn DisplayAndSpaceReading,
        writer: &'a dyn WindowWriting,
    ) -> Self {
        Self {
            desktop,
            displays,
            writer,
            attempts: RESTORE_ATTEMPTS,
            settle: RESTORE_SETTLE,
        }
    }

    pub(in crate::legacy::restore) fn with_policy(
        mut self,
        attempts: usize,
        settle: Duration,
    ) -> Self {
        self.attempts = attempts.max(1);
        self.settle = settle;
        self
    }

    /// Restores the engine's own parked windows when the inventory is
    /// unreadable. Identity and Space membership are still live facts, so the
    /// windows this engine parked offscreen must be attempted; every failure
    /// is counted so the caller cannot report a clean quit.
    ///
    /// `deadline` is the parallel pass's wall-clock budget. The fallback runs
    /// on the calling thread, so without it the no-inventory path would be the
    /// one place a shutdown could still run past the pass deadline. The
    /// sequential service passes `None`: its historical behavior has no
    /// deadline.
    pub(in crate::legacy::restore) fn restore_without_inventory(
        &self,
        parked: &BTreeSet<LogicalWindowId>,
        areas: &ScreenAreas,
        diagnostics: &dyn DiagnosticsReporting,
        deadline: Option<RestoreDeadline>,
    ) -> usize {
        let windows = parked.iter().copied().collect::<Vec<_>>();
        let mut unrestored = 0;
        for (position, window_id) in windows.iter().enumerate() {
            if deadline.is_some_and(|deadline| deadline.spent()) {
                let remaining = windows.len() - position;
                if let Some(deadline) = deadline {
                    deadline.report(diagnostics, None, remaining);
                }
                unrestored += remaining;
                break;
            }
            if self.restore_window(*window_id, true, areas, diagnostics) {
                unrestored += 1;
            }
        }
        unrestored
    }

    /// One candidate's complete restore sequence. Returns `true` when the
    /// window was not brought back on screen: the write was attempted and did
    /// not land, its Space was unreadable, or the pass had to skip it — the
    /// application keeps the window out of the way, refuses to move it, or no
    /// live read could describe it. A skip is not a success (ADR-0032): the
    /// candidate stays where it was, so every skip is diagnosed and counted,
    /// which is exactly the count [`super::super::RestoreService::graceful_restore`]
    /// reports.
    pub(in crate::legacy::restore) fn restore_window(
        &self,
        window_id: LogicalWindowId,
        is_parked: bool,
        areas: &ScreenAreas,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> bool {
        let live = self.restore_live_window(window_id);
        match live.as_ref() {
            // A window the application itself is keeping out of the way is
            // not ours to move. Leaving it alone still leaves the candidate
            // where it was — including a parked window Accessibility
            // describes as minimized — so the skip is diagnosed and counted
            // instead of hiding behind a clean quit (ADR-0032 — a skipped
            // write is not a success).
            Some(window) if must_leave_alone(window) => {
                report_window_failure(
                    diagnostics,
                    "window restore skipped: the application keeps the window out of the way",
                    window_id,
                    leave_alone_reason(window),
                    window.title.as_deref(),
                    &[],
                );
                return true;
            }
            // A readable AX element that says `is_movable == false` still
            // leaves the write to the application. The candidate stays where
            // it was, so the skip is diagnosed and counted like any other
            // (ADR-0032 — a skipped write is not a success).
            Some(window) if !is_parked && !is_worth_restoring(window) => {
                report_window_failure(
                    diagnostics,
                    "window restore skipped: the application reports the window immovable",
                    window_id,
                    "is_movable is false and the window carries Accessibility facts".into(),
                    window.title.as_deref(),
                    &[],
                );
                return true;
            }
            // A parked window is this engine's own offscreen placement. It
            // must be attempted even when Accessibility cannot describe it:
            // a live AX read can come back empty while the Space scope below
            // still admits the window. Skipping it left an invisible window
            // behind while `unrestored` stayed 0, and `slat quit` printed a
            // clean exit.
            Some(_) => {}
            None if is_parked => {}
            None => {
                report_window_failure(
                    diagnostics,
                    "window restore skipped: the window could not be read",
                    window_id,
                    "no live read answered for the window".into(),
                    None,
                    &[],
                );
                return true;
            }
        }
        // A window of a background Space is movable now: the write changes
        // the frame, never the Space membership, so the window is back on
        // its own display the next time the user visits that Space. A
        // window whose Space cannot be read is different: the write would
        // be skipped without knowing whether it was needed, so it is
        // diagnosed and counted (ADR-0032 — a skipped write is not a
        // success).
        let (spaces, on_visible_space) = match self.space_scope(window_id, &areas.visible_spaces) {
            SpaceScope::Readable { spaces, visible } => (spaces, visible),
            SpaceScope::Unreadable(reason) => {
                if let Some(reason) = reason {
                    report_window_error(
                        diagnostics,
                        "window Space unreadable during restore",
                        window_id,
                        reason,
                        live.as_ref().and_then(|window| window.title.as_deref()),
                    );
                }
                return true;
            }
        };
        let title = live.and_then(|window| window.title);
        let restore_rect = centered(RESTORE_SIZE, areas.target_for(&spaces));
        !self.place(
            window_id,
            restore_rect,
            &areas.screens,
            title.as_deref(),
            &spaces,
            on_visible_space,
            diagnostics,
        )
    }
}

pub(in crate::legacy::restore) fn is_worth_restoring(window: &LiveWindow) -> bool {
    !window.is_minimized
        && !window.is_full_screen
        && !window.is_hidden
        // `is_movable` is `facts.is_some_and(..)`, so a window the adapter
        // could not describe reads as immovable. That is a missing fact, not
        // the application refusing to move: treating it as a refusal skipped
        // the write and reported `unrestored: 0` for a window the WindowServer
        // showed offscreen (ADR-0032 — a skipped write is not a success).
        // Attempt the write and count a real failure instead. A readable AX
        // element that says `is_movable == false` still leaves the window to
        // the application.
        && (window.is_movable || !window.has_accessibility_facts())
}

/// States in which the application itself is keeping the window out of the
/// user's way. Moving it would fight that choice, so restore leaves it alone.
fn must_leave_alone(window: &LiveWindow) -> bool {
    window.is_minimized || window.is_full_screen || window.is_hidden
}

/// Names the states [`must_leave_alone`] reacted to, for the skip diagnostic.
pub(in crate::legacy::restore) fn leave_alone_reason(window: &LiveWindow) -> String {
    let mut states = Vec::new();
    if window.is_minimized {
        states.push("minimized");
    }
    if window.is_full_screen {
        states.push("full screen");
    }
    if window.is_hidden {
        states.push("hidden");
    }
    states.join(", ")
}
