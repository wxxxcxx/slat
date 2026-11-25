//! Rescue and graceful-restore policy shared by the daemon and system probe.

use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, LiveWindow,
    ReadError, Rect, Size, WindowFilterOptions, WindowId, WindowReading, WindowWriteError,
    WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::Duration;

pub const RESCUE_SIZE: Size = Size::new(600.0, 400.0);
pub const RESTORE_SIZE: Size = Size::new(700.0, 500.0);
pub const RESTORE_ATTEMPTS: usize = 3;
pub const RESTORE_SETTLE: Duration = Duration::from_millis(300);
const FALLBACK_SCREEN: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
const EDGE_SLOP: f64 = 5.0;

/// Counts from one orphan-rescue pass. `offscreen` is the number of writes
/// attempted; `moved` is the number that were observed on a visible display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RescueOutcome {
    pub scanned: usize,
    pub readable: usize,
    pub offscreen: usize,
    pub moved: usize,
}

impl RescueOutcome {
    pub const fn new(scanned: usize, readable: usize, offscreen: usize, moved: usize) -> Self {
        Self {
            scanned,
            readable,
            offscreen,
            moved,
        }
    }

    pub const fn unreadable(self) -> usize {
        self.scanned.saturating_sub(self.readable)
    }

    pub const fn refused(self) -> usize {
        self.offscreen.saturating_sub(self.moved)
    }
}

/// User-facing rescue result. The CLI uses both halves: `is_failure` chooses
/// the exit code and `message` is the only text printed for a successful RPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RescueSummary {
    pub message: String,
    pub is_failure: bool,
}

impl RescueSummary {
    pub fn describe(outcome: RescueOutcome) -> Self {
        if outcome.offscreen > 0 && outcome.moved < outcome.offscreen {
            return Self {
                message: format!(
                    "⚠️ Rescue incomplete: moved {} of {}, {} refused (see `log show --predicate 'subsystem == \"com.spool\"'`)",
                    outcome.moved,
                    outcome.offscreen,
                    outcome.refused(),
                ),
                is_failure: true,
            };
        }
        if outcome.offscreen == 0 && outcome.unreadable() > 0 {
            return Self {
                message: format!(
                    "⚠️ Rescue could not verify any window: {} of {} windows could not be read (Accessibility may be pointing at another Space). Nothing was moved.",
                    outcome.unreadable(),
                    outcome.scanned,
                ),
                is_failure: true,
            };
        }
        if outcome.offscreen == 0 {
            return Self {
                message: "Nothing to rescue: no window was parked offscreen.".into(),
                is_failure: false,
            };
        }
        Self {
            message: format!(
                "✅ Rescued all offscreen parked windows to visible screen area. Moved {} window(s).",
                outcome.moved
            ),
            is_failure: false,
        }
    }
}

pub fn centered(size: Size, bounds: Rect) -> Rect {
    Rect::new(
        bounds.origin.x + bounds.size.width / 2.0 - size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0 - size.height / 2.0,
        size.width,
        size.height,
    )
}

/// A window is offscreen only when it is outside every display. The single
/// display test deliberately keeps the historical right/bottom/left slop and
/// does not reject windows above the menu bar.
pub fn is_offscreen(frame: Rect, screens: &[Rect]) -> bool {
    screens.iter().all(|screen| is_outside(frame, *screen))
}

fn is_outside(frame: Rect, screen: Rect) -> bool {
    frame.origin.x >= screen.origin.x + screen.size.width - EDGE_SLOP
        || frame.origin.y >= screen.origin.y + screen.size.height - EDGE_SLOP
        || frame.origin.x + frame.size.width <= screen.origin.x + EDGE_SLOP
}

/// Restore success follows the user-visible outcome, not equality to the
/// requested frame: a system-clamped size is acceptable as long as the whole
/// window fits inside one display's visible area.
pub fn frame_is_visible(frame: Rect, screens: &[Rect]) -> bool {
    screens.iter().any(|screen| {
        frame.origin.x >= screen.origin.x
            && frame.origin.y >= screen.origin.y
            && frame.origin.x + frame.size.width <= screen.origin.x + screen.size.width
            && frame.origin.y + frame.size.height <= screen.origin.y + screen.size.height
    })
}

/// Production rescue/restore algorithm over capability ports. The daemon and
/// the real system probe call this exact implementation; tests inject fake
/// window readers and writers at the same public boundary.
pub struct RestoreService<'a> {
    desktop: &'a dyn WindowReading,
    displays: &'a dyn DisplayAndSpaceReading,
    writer: &'a dyn WindowWriting,
    diagnostics: &'a dyn DiagnosticsReporting,
    attempts: usize,
    settle: Duration,
}

impl<'a> RestoreService<'a> {
    pub fn new(
        desktop: &'a dyn WindowReading,
        displays: &'a dyn DisplayAndSpaceReading,
        writer: &'a dyn WindowWriting,
        diagnostics: &'a dyn DiagnosticsReporting,
    ) -> Self {
        Self {
            desktop,
            displays,
            writer,
            diagnostics,
            attempts: RESTORE_ATTEMPTS,
            settle: RESTORE_SETTLE,
        }
    }

    pub fn with_policy(mut self, attempts: usize, settle: Duration) -> Self {
        self.attempts = attempts.max(1);
        self.settle = settle;
        self
    }

    /// Rescue only windows that were not parked by this engine. `parked`
    /// answers from the existing layout memory; it is not a second restore
    /// state.
    pub fn orphan_rescue(&self, parked: impl Fn(WindowId) -> bool) -> RescueOutcome {
        let (screens, target) = self.screen_areas();
        self.wait_for_snapshot();
        let windows = match self
            .desktop
            .windows(WindowFilterOptions::standard_visible(), None)
        {
            Ok(windows) => windows,
            Err(error) => {
                report_global_error(self.diagnostics, "rescue window enumeration failed", error);
                return RescueOutcome::new(0, 0, 0, 0);
            }
        };

        let rescue_rect = centered(RESCUE_SIZE, target);
        let mut readable = 0;
        let mut offscreen = 0;
        let mut moved = 0;

        for metadata in &windows {
            let live = match self.fresh_live_window(metadata.id) {
                Ok(Some(live)) => live,
                Ok(None) => {
                    report_window_error(
                        self.diagnostics,
                        "window frame unreadable during rescue",
                        metadata.id,
                        "window disappeared before its frame was read".into(),
                        None,
                    );
                    continue;
                }
                Err(error) => {
                    report_window_error(
                        self.diagnostics,
                        "window frame unreadable during rescue",
                        metadata.id,
                        error.to_string(),
                        None,
                    );
                    continue;
                }
            };
            let Some(frame) = live.frame else {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    metadata.id,
                    "Accessibility returned no frame".into(),
                    live.title.as_deref(),
                );
                continue;
            };
            readable += 1;

            if parked(metadata.id) {
                continue;
            }
            if !is_offscreen(frame, &screens) {
                continue;
            }

            offscreen += 1;
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), metadata.id.0.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "window rescued from offscreen",
                fields,
                BTreeMap::new(),
            ));
            if self.place(metadata.id, rescue_rect, &screens, live.title.as_deref()) {
                moved += 1;
            }
        }

        RescueOutcome::new(windows.len(), readable, offscreen, moved)
    }

    /// Restore every managed offscreen window, including this engine's own
    /// parked windows. `managed` and `parked` are projections of existing tree
    /// membership and layout memory.
    pub fn graceful_restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
        let (screens, target) = self.screen_areas();
        let restore_rect = centered(RESTORE_SIZE, target);
        let managed = managed.iter().copied().collect::<BTreeSet<_>>();
        self.wait_for_snapshot();
        let metadata = match self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        {
            Ok(windows) => windows,
            Err(error) => {
                report_global_error(self.diagnostics, "restore window enumeration failed", error);
                return 0;
            }
        };
        let by_id = metadata
            .into_iter()
            .map(|window| (window.id, window))
            .collect::<BTreeMap<_, _>>();

        let mut candidates = parked.iter().copied().collect::<BTreeSet<_>>();
        for window in by_id.values() {
            if managed.contains(&window.id)
                && window.layer == crate::WindowLayer::Normal
                && window
                    .cg_bounds
                    .is_some_and(|frame| is_offscreen(frame, &screens))
            {
                candidates.insert(window.id);
            }
        }

        let mut unrestored = 0;
        for window_id in candidates {
            let is_parked = parked.contains(&window_id);
            let live = self.fresh_live_window(window_id).ok().flatten();
            match live.as_ref() {
                // A window the application itself is keeping out of the way is
                // not ours to move.
                Some(window) if must_leave_alone(window) => continue,
                Some(window) if !is_parked && !is_worth_restoring(window) => continue,
                // A parked window is this engine's own offscreen placement. It
                // must be attempted even when Accessibility cannot describe it:
                // a window in a Space that is not active is outside `AXWindows`,
                // so `live_window` answers `frame: None` and is_movable false.
                // Skipping it left an invisible window behind while `unrestored`
                // stayed 0, and `spool quit` printed a clean exit.
                Some(_) => {}
                None if is_parked => {}
                None => continue,
            }
            let title = live.and_then(|window| window.title);
            if !self.place(window_id, restore_rect, &screens, title.as_deref()) {
                unrestored += 1;
            }
        }
        unrestored
    }

    fn screen_areas(&self) -> (Vec<Rect>, Rect) {
        let displays = match self.displays.displays() {
            Ok(displays) if !displays.is_empty() => displays,
            Ok(_) => {
                return (vec![FALLBACK_SCREEN], FALLBACK_SCREEN);
            }
            Err(error) => {
                report_global_error(
                    self.diagnostics,
                    "display inventory unreadable during restore",
                    error,
                );
                return (vec![FALLBACK_SCREEN], FALLBACK_SCREEN);
            }
        };
        let target = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .map(|display| display.visible_frame)
            .unwrap_or(FALLBACK_SCREEN);
        (
            displays
                .iter()
                .map(|display| display.visible_frame)
                .collect(),
            target,
        )
    }

    fn place(
        &self,
        window_id: WindowId,
        target: Rect,
        screens: &[Rect],
        known_title: Option<&str>,
    ) -> bool {
        let mut last_refusal: Option<WindowWriteError> = None;
        for attempt in 0..self.attempts {
            if let Err(error) = self.writer.place(window_id, target, true) {
                last_refusal = Some(error);
            }
            if self.window_landed(window_id, screens) {
                return true;
            }
            thread::sleep(self.settle);
            if self.window_landed(window_id, screens) {
                return true;
            }
            if attempt + 1 < self.attempts
                && self.desktop.live_window(window_id).ok().flatten().is_none()
            {
                break;
            }
        }

        if let Some(error) = last_refusal {
            report_window_error(
                self.diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                known_title,
            );
        } else {
            let actual = self
                .desktop
                .window_server_frame(window_id)
                .or_else(|| {
                    self.fresh_live_window(window_id)
                        .ok()
                        .flatten()
                        .and_then(|window| window.frame)
                })
                .map(describe_rect)
                .unwrap_or_else(|| "unreadable".into());
            report_window_error(
                self.diagnostics,
                "window did not come back on screen",
                window_id,
                format!("target {}, actual {}", describe_rect(target), actual),
                known_title,
            );
        }
        false
    }

    fn window_landed(&self, window_id: WindowId, screens: &[Rect]) -> bool {
        // The WindowServer's frame is the user-visible truth. It covers a
        // window in another Space that Accessibility cannot enumerate, and it
        // is readable while the AX snapshot generation is invalid. Only when
        // the adapter cannot answer does the application's AX frame stand in.
        if let Some(frame) = self.desktop.window_server_frame(window_id) {
            return frame_is_visible(frame, screens);
        }
        self.fresh_live_window(window_id)
            .ok()
            .flatten()
            .and_then(|window| window.frame)
            .is_some_and(|frame| frame_is_visible(frame, screens))
    }

    /// Waits for an un-invalidated generation for one inventory read and then
    /// releases it.
    ///
    /// Rescue and restore both write windows, and every write invalidates the
    /// shared snapshot. Holding a generation across those writes would make
    /// the inventory read see a world from before them.
    fn wait_for_snapshot(&self) {
        self.desktop.ensure_window_snapshot();
        self.desktop.commit_window_snapshot();
    }

    /// One live AX read for a window rescue or restore is about to write.
    ///
    /// The window writes preceding this read invalidate the shared snapshot,
    /// and [`WindowReading::ensure_window_snapshot`] answers the reads that
    /// follow from a pinned generation. A pin taken before the writes freezes
    /// every frame at its pre-write value: on the real shutdown path the
    /// windows did come back on screen, while this readback kept reporting the
    /// parked frame, so every restored window was counted and logged as
    /// unrestored. Waiting for a generation captured after the write and
    /// releasing the pin immediately keeps the readback truthful.
    ///
    /// This is the *application's* statement about the window. Landing is
    /// judged by [`WindowReading::window_server_frame`] instead, because AX can
    /// lag or disagree and cannot describe a window in another Space.
    fn fresh_live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        self.desktop.ensure_window_snapshot();
        let live = self.desktop.live_window(window_id);
        self.desktop.commit_window_snapshot();
        live
    }
}

fn is_worth_restoring(window: &crate::LiveWindow) -> bool {
    !window.is_minimized && !window.is_full_screen && window.is_movable && !window.is_hidden
}

/// States in which the application itself is keeping the window out of the
/// user's way. Moving it would fight that choice, so restore leaves it alone.
fn must_leave_alone(window: &crate::LiveWindow) -> bool {
    window.is_minimized || window.is_full_screen || window.is_hidden
}

fn report_global_error(diagnostics: &dyn DiagnosticsReporting, message: &str, error: ReadError) {
    let mut fields = BTreeMap::new();
    fields.insert("reason".into(), error.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        BTreeMap::new(),
    ));
}

fn report_window_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: WindowId,
    reason: String,
    title: Option<&str>,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("reason".into(), reason);
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        private_fields,
    ));
}

fn describe_rect(rect: Rect) -> String {
    format!(
        "({:.0},{:.0}) {:.0}x{:.0}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

#[cfg(test)]
mod tests {
    use super::{RescueOutcome, RescueSummary, centered, is_offscreen};
    use crate::{Rect, Size};

    #[test]
    fn rescue_summary_never_reports_complete_when_a_write_was_refused() {
        let outcome = RescueOutcome::new(4, 4, 4, 3);
        let summary = RescueSummary::describe(outcome);
        assert!(summary.is_failure);
        assert!(summary.message.contains("moved 3 of 4"));
        assert!(!summary.message.contains("Rescued all"));
    }

    #[test]
    fn unreadable_windows_are_not_reported_as_nothing_to_rescue() {
        let summary = RescueSummary::describe(RescueOutcome::new(3, 0, 0, 0));
        assert!(summary.is_failure);
        assert!(summary.message.contains("could not verify any window"));
        assert!(!summary.message.contains("Nothing to rescue"));
    }

    #[test]
    fn clean_and_empty_rescues_have_distinct_success_text() {
        assert!(
            RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4))
                .message
                .contains("Moved 4")
        );
        assert!(!RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4)).is_failure);
        let empty = RescueSummary::describe(RescueOutcome::new(2, 2, 0, 0));
        assert_eq!(
            empty.message,
            "Nothing to rescue: no window was parked offscreen."
        );
        assert!(!empty.is_failure);
    }

    #[test]
    fn visibility_requires_every_edge_to_fit_inside_one_display() {
        let screens = [
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Rect::new(1000.0, 0.0, 1000.0, 800.0),
        ];
        assert!(is_offscreen(
            Rect::new(2200.0, 50.0, 500.0, 400.0),
            &screens
        ));
        assert!(!is_offscreen(
            Rect::new(1050.0, 50.0, 500.0, 400.0),
            &screens
        ));
    }

    #[test]
    fn rescue_and_restore_use_their_historical_centered_sizes() {
        let screen = Rect::new(100.0, 50.0, 1000.0, 800.0);
        assert_eq!(
            centered(Size::new(600.0, 400.0), screen),
            Rect::new(300.0, 250.0, 600.0, 400.0)
        );
    }
}
