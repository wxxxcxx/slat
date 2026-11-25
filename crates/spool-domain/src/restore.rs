//! Rescue and graceful-restore policy shared by the daemon and system probe.

use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, LiveWindow,
    ReadError, Rect, Size, SpaceId, WindowFilterOptions, WindowId, WindowReading, WindowWriteError,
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

/// The display and Space inventory one rescue or restore pass works from.
struct ScreenAreas {
    screens: Vec<Rect>,
    /// Each display with the Spaces it owns, so a window of a background Space
    /// is restored onto the display that will show it rather than onto the
    /// active one.
    displays: Vec<DisplayArea>,
    target: Rect,
    /// Every Space a display currently shows. `None` means the Space inventory
    /// could not be read; ADR-0032 forbids reading that as "no window is in a
    /// visible Space", so callers must stop moving windows instead.
    visible_spaces: Option<BTreeSet<SpaceId>>,
}

struct DisplayArea {
    visible_frame: Rect,
    spaces: BTreeSet<SpaceId>,
}

/// What the live Space membership says about moving one window right now.
enum SpaceScope {
    /// The membership was read. `visible` says at least one of the window's
    /// Spaces is shown by a display. A background Space is still movable: the
    /// write changes the frame, never the Space membership, so the window is
    /// back on its own display the next time the user visits that Space.
    Readable { spaces: Vec<SpaceId>, visible: bool },
    /// The membership could not be read. The `Some` reason is reported per
    /// window; `None` means the whole visible-Space inventory was already
    /// diagnosed once for the pass.
    Unreadable(Option<String>),
}

impl ScreenAreas {
    /// The inventory used when the display read itself failed. Frames are still
    /// judged against a nominal screen, but nothing may be moved: without a
    /// display there is no visible Space to scope the write to.
    fn fallback() -> Self {
        Self {
            screens: vec![FALLBACK_SCREEN],
            displays: Vec::new(),
            target: FALLBACK_SCREEN,
            visible_spaces: None,
        }
    }

    /// Where a window of these Spaces belongs. The display that owns one of
    /// the window's Spaces shows it, so centring the window there is what the
    /// user will see when that Space is active. Falls back to the active
    /// display when the ownership is unknown.
    fn target_for(&self, spaces: &[SpaceId]) -> Rect {
        self.displays
            .iter()
            .find(|display| spaces.iter().any(|space| display.spaces.contains(space)))
            .map_or(self.target, |display| display.visible_frame)
    }
}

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
    ///
    /// A window of a background Space is rescued too: frame writes do not
    /// change Space membership, so bringing it back onto its own display is
    /// safe and does not migrate it into the visible Space. Only an unreadable
    /// Space membership stops the move (ADR-0032).
    pub fn orphan_rescue(&self, parked: impl Fn(WindowId) -> bool) -> RescueOutcome {
        let areas = self.screen_areas();
        let screens = &areas.screens;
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
            if !is_offscreen(frame, screens) {
                continue;
            }
            let (spaces, on_visible_space) =
                match self.space_scope(metadata.id, &areas.visible_spaces) {
                    SpaceScope::Readable { spaces, visible } => (spaces, visible),
                    SpaceScope::Unreadable(Some(reason)) => {
                        report_window_error(
                            self.diagnostics,
                            "window Space unreadable during rescue",
                            metadata.id,
                            reason,
                            live.title.as_deref(),
                        );
                        continue;
                    }
                    SpaceScope::Unreadable(None) => continue,
                };

            offscreen += 1;
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), metadata.id.0.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "window rescued from offscreen",
                fields,
                BTreeMap::new(),
            ));
            let rescue_rect = centered(RESCUE_SIZE, areas.target_for(&spaces));
            if self.place(
                metadata.id,
                rescue_rect,
                screens,
                live.title.as_deref(),
                &spaces,
                on_visible_space,
            ) {
                moved += 1;
            }
        }

        RescueOutcome::new(windows.len(), readable, offscreen, moved)
    }

    /// Restore every managed offscreen window, including this engine's own
    /// parked windows, and including windows of a background Space. `managed`
    /// and `parked` are projections of existing tree membership and layout
    /// memory.
    ///
    /// The returned count is the number of windows this pass tried and failed
    /// to move plus the candidates whose Space was unreadable. A window of a
    /// background Space is not out of scope: its element is reached through
    /// the adapter's off-Space locator, its frame is restored onto the display
    /// that owns its Space, and its Space membership is left unchanged.
    pub fn graceful_restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
        let areas = self.screen_areas();
        let screens = &areas.screens;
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
                    .is_some_and(|frame| is_offscreen(frame, screens))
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
                // a live AX read can come back empty while the Space scope below
                // still admits the window. Skipping it left an invisible window
                // behind while `unrestored` stayed 0, and `spool quit` printed a
                // clean exit.
                Some(_) => {}
                None if is_parked => {}
                None => continue,
            }
            // A window of a background Space is movable now: the write changes
            // the frame, never the Space membership, so the window is back on
            // its own display the next time the user visits that Space. A
            // window whose Space cannot be read is different: the write would
            // be skipped without knowing whether it was needed, so it is
            // diagnosed and counted (ADR-0032 — a skipped write is not a
            // success).
            let (spaces, on_visible_space) =
                match self.space_scope(window_id, &areas.visible_spaces) {
                    SpaceScope::Readable { spaces, visible } => (spaces, visible),
                    SpaceScope::Unreadable(reason) => {
                        if let Some(reason) = reason {
                            report_window_error(
                                self.diagnostics,
                                "window Space unreadable during restore",
                                window_id,
                                reason,
                                live.as_ref().and_then(|window| window.title.as_deref()),
                            );
                        }
                        unrestored += 1;
                        continue;
                    }
                };
            let title = live.and_then(|window| window.title);
            let restore_rect = centered(RESTORE_SIZE, areas.target_for(&spaces));
            if !self.place(
                window_id,
                restore_rect,
                screens,
                title.as_deref(),
                &spaces,
                on_visible_space,
            ) {
                unrestored += 1;
            }
        }
        unrestored
    }

    fn screen_areas(&self) -> ScreenAreas {
        let displays = match self.displays.displays() {
            Ok(displays) if !displays.is_empty() => displays,
            Ok(_) => return ScreenAreas::fallback(),
            Err(error) => {
                report_global_error(
                    self.diagnostics,
                    "display inventory unreadable during restore",
                    error,
                );
                return ScreenAreas::fallback();
            }
        };
        let target = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first())
            .map(|display| display.visible_frame)
            .unwrap_or(FALLBACK_SCREEN);
        let mut visible_spaces = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<BTreeSet<_>>();
        if visible_spaces.is_empty() {
            // A display read can succeed while the Space inventory behind it is
            // unavailable (`SkyLight` failed, so every `current_space` is
            // `None`). The active Space is the one fact left that can say what
            // the user is looking at.
            match self.displays.active_space() {
                Ok(Some(space)) => {
                    visible_spaces.insert(space);
                }
                Ok(None) => {
                    report_global_error(
                        self.diagnostics,
                        "visible Space inventory unreadable during restore",
                        ReadError::Unavailable("no display reported a current Space".into()),
                    );
                }
                Err(error) => {
                    report_global_error(
                        self.diagnostics,
                        "visible Space inventory unreadable during restore",
                        error,
                    );
                }
            }
        }
        ScreenAreas {
            screens: displays
                .iter()
                .map(|display| display.visible_frame)
                .collect(),
            displays: displays
                .iter()
                .map(|display| DisplayArea {
                    visible_frame: display.visible_frame,
                    spaces: display
                        .spaces
                        .as_ref()
                        .map(|spaces| spaces.iter().map(|space| space.id).collect())
                        .unwrap_or_default(),
                })
                .collect(),
            target,
            visible_spaces: (!visible_spaces.is_empty()).then_some(visible_spaces),
        }
    }

    /// Reads the Space one window lives in, at the write point rather than from
    /// a cache: `window → Space` is a failing live fact (ADR-0034), so reading
    /// it here keeps a stale attribution out of the decision.
    ///
    /// A readable membership is movable whether or not a display currently
    /// shows one of its Spaces. The write is a frame write: it does not change
    /// membership, and the target is computed from the display that owns the
    /// window's Space. Only an unreadable membership is conservative.
    fn space_scope(
        &self,
        window_id: WindowId,
        visible_spaces: &Option<BTreeSet<SpaceId>>,
    ) -> SpaceScope {
        let Some(visible) = visible_spaces else {
            // The pass already diagnosed the unreadable inventory once.
            return SpaceScope::Unreadable(None);
        };
        match self.displays.spaces_of_window(window_id) {
            Ok(Some(spaces)) => SpaceScope::Readable {
                visible: spaces.iter().any(|space| visible.contains(space)),
                spaces,
            },
            Ok(None) => SpaceScope::Unreadable(Some("Space membership unavailable".into())),
            Err(error) => SpaceScope::Unreadable(Some(error.to_string())),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place(
        &self,
        window_id: WindowId,
        target: Rect,
        screens: &[Rect],
        known_title: Option<&str>,
        spaces: &[SpaceId],
        on_visible_space: bool,
    ) -> bool {
        let mut last_refusal: Option<WindowWriteError> = None;
        for attempt in 0..self.attempts {
            if let Err(error) = self.write_frame(window_id, target, on_visible_space) {
                last_refusal = Some(error);
            }
            if self.window_landed(window_id, screens) {
                return true;
            }
            thread::sleep(self.settle);
            if self.window_landed(window_id, screens) {
                return true;
            }
            if attempt + 1 < self.attempts && self.window_disappeared(window_id) {
                break;
            }
        }

        if let Some(error) = last_refusal {
            report_window_failure(
                self.diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                known_title,
                spaces,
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
            report_window_failure(
                self.diagnostics,
                "window did not come back on screen",
                window_id,
                format!("target {}, actual {}", describe_rect(target), actual),
                known_title,
                spaces,
            );
        }
        false
    }

    /// One frame write, choosing the locator for how the window is reachable.
    ///
    /// A window of a background Space is absent from `AXWindows`, so the
    /// ordinary locator is known to answer `WindowNotFound`; writing through
    /// the adapter's bounded off-Space locator is the only way to move it. A
    /// window of a visible Space that still cannot be enumerated (multi-window
    /// application, stale snapshot) gets the same fallback after the ordinary
    /// attempt, which is what makes "enumeration missed it" different from
    /// "the write failed".
    fn write_frame(
        &self,
        window_id: WindowId,
        target: Rect,
        on_visible_space: bool,
    ) -> Result<(), WindowWriteError> {
        if !on_visible_space {
            return self.writer.place_off_space(window_id, target, true);
        }
        match self.writer.place(window_id, target, true) {
            Err(WindowWriteError::WindowNotFound(_)) => {
                self.writer.place_off_space(window_id, target, true)
            }
            other => other,
        }
    }

    /// Whether both locators agree the window is gone.
    ///
    /// `live_window` cannot describe a window of a background Space — exactly
    /// the case restore now handles — so its silence alone must not end the
    /// retries. The WindowServer frame answers for off-Space windows and is the
    /// authoritative absence.
    fn window_disappeared(&self, window_id: WindowId) -> bool {
        self.desktop.window_server_frame(window_id).is_none()
            && self.desktop.live_window(window_id).ok().flatten().is_none()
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
    report_window_failure(diagnostics, message, window_id, reason, title, &[]);
}

/// [`report_window_error`] with the window's live Space membership attached.
///
/// A failed restore of a background-Space window is only actionable if the
/// diagnostic names the Space the window belongs to: the window id alone does
/// not say which Space's display must be inspected on the real machine.
fn report_window_failure(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: WindowId,
    reason: String,
    title: Option<&str>,
    spaces: &[SpaceId],
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("reason".into(), reason);
    if !spaces.is_empty() {
        fields.insert(
            "spaces".into(),
            spaces
                .iter()
                .map(|space| space.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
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
