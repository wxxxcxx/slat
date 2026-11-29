//! Rescue and graceful-restore policy shared by the daemon and system probe.

use crate::display::owner_display_for_any;
use crate::layout::calculate_offscreen_rect;
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, DisplayInfo,
    LiveWindow, OffscreenCorner, ProcessId, ReadError, Rect, Size, SpaceId, Window,
    WindowFilterOptions, WindowId, WindowLayer, WindowReading, WindowWriteError, WindowWriting,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

pub const RESCUE_SIZE: Size = Size::new(600.0, 400.0);
pub const RESTORE_SIZE: Size = Size::new(700.0, 500.0);
pub const RESTORE_ATTEMPTS: usize = 3;
pub const RESTORE_SETTLE: Duration = Duration::from_millis(300);
/// Bounded retries for the inventory read when the shared snapshot was
/// invalidated underneath it. Each retry waits for a fresh generation.
pub const RESTORE_ENUMERATION_ATTEMPTS: usize = 3;
/// Wall-clock ceiling for one parallel restore pass. Applications run
/// concurrently, so this bounds shutdown even when several of them are slow;
/// a group past the deadline counts its remaining windows as unrestored.
pub const RESTORE_DEADLINE: Duration = Duration::from_secs(10);
/// Upper bound on applications restored at the same time.
pub const RESTORE_MAX_PARALLEL_APPS: usize = 8;
const FALLBACK_SCREEN: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
const EDGE_SLOP: f64 = 5.0;

/// The display and Space inventory one rescue or restore pass works from.
struct ScreenAreas {
    screens: Vec<Rect>,
    /// The display inventory, so a window of a background Space is restored
    /// onto the display that owns its Space (ADR-0035) rather than onto the
    /// active one.
    displays: Vec<DisplayInfo>,
    target: Rect,
    /// Every Space a display currently shows. `None` means the Space inventory
    /// could not be read; ADR-0032 forbids reading that as "no window is in a
    /// visible Space", so callers must stop moving windows instead.
    visible_spaces: Option<BTreeSet<SpaceId>>,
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
    /// user will see when that Space is active. The owner is the same derived
    /// answer every other reader gets (ADR-0035). Falls back to the active
    /// display when no display lists the window's Spaces.
    fn target_for(&self, spaces: &[SpaceId]) -> Rect {
        owner_display_for_any(&self.displays, spaces)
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

/// Where a parked window has to be written after a display topology change.
///
/// The park frames come from `calculate_offscreen_rect`, i.e. the edge of the
/// display that owned the window's Space at park time. Once that display is
/// gone, those frames sit outside every remaining display (Spec §5.2). This is
/// the one place the hot-plug path may write geometry, and it only ever
/// re-anchors a window this engine parked itself.
///
/// `None` means the window needs no write: its parked frame still lies outside
/// at least one current display, or there is no display to anchor to.
///
/// The target display is the one that owns the window's Space when that
/// display is still in the current inventory (ADR-0035); otherwise the active
/// display, because the owner — and the Space with it — is on the display that
/// just disappeared. The frame keeps its size and only moves to that display's
/// offscreen corner: the parked frame is never user-visible, so no content is
/// lost, and rewriting its *size* would corrupt the restore back to a real
/// frame.
pub fn reanchored_park_frame(
    parked: Rect,
    displays: &[DisplayInfo],
    spaces: &[SpaceId],
    corner: OffscreenCorner,
) -> Option<Rect> {
    let screens = displays
        .iter()
        .map(|display| display.visible_frame)
        .collect::<Vec<_>>();
    if screens.is_empty() || !is_offscreen(parked, &screens) {
        return None;
    }
    let display = owner_display_for_any(displays, spaces)
        .or_else(|| displays.iter().find(|display| display.is_active))
        .or_else(|| displays.first())?;
    let frame = calculate_offscreen_rect(parked.size, display.visible_frame, corner);
    (frame != parked).then_some(frame)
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
    core: RestoreCore<'a>,
    diagnostics: &'a dyn DiagnosticsReporting,
}

impl<'a> RestoreService<'a> {
    pub fn new(
        desktop: &'a dyn WindowReading,
        displays: &'a dyn DisplayAndSpaceReading,
        writer: &'a dyn WindowWriting,
        diagnostics: &'a dyn DiagnosticsReporting,
    ) -> Self {
        Self {
            core: RestoreCore::new(desktop, displays, writer),
            diagnostics,
        }
    }

    pub fn with_policy(mut self, attempts: usize, settle: Duration) -> Self {
        self.core = self.core.with_policy(attempts, settle);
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
        let areas = self.core.screen_areas(self.diagnostics);
        let screens = &areas.screens;
        self.core.wait_for_snapshot();
        let windows = match self
            .core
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
            let live = match self.core.fresh_live_window(metadata.id) {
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
                match self.core.space_scope(metadata.id, &areas.visible_spaces) {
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
            if self.core.place(
                metadata.id,
                rescue_rect,
                screens,
                live.title.as_deref(),
                &spaces,
                on_visible_space,
                self.diagnostics,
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
    ///
    /// When the window inventory cannot be read even after bounded retries,
    /// the pass does not report success: the engine's own parked windows are
    /// still known by identity, so they are attempted without the inventory
    /// and their failures are counted (ADR-0032 — a failed read is not "no
    /// change", and a skipped write is not a success).
    pub fn graceful_restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
        let areas = self.core.screen_areas(self.diagnostics);
        let parked = parked.iter().copied().collect::<BTreeSet<_>>();
        let Some(plan) = self.core.plan(managed, &parked, &areas, self.diagnostics) else {
            // The fallback restores the windows this engine knows by identity,
            // but the pass still lacks the inventory needed to know whether
            // every managed window was handled. Count the failed read itself
            // so a quit can never print a clean exit for an incomplete pass
            // (ADR-0032 — a failed read is not "nothing left to restore").
            return 1 + self.core.restore_without_inventory(
                &parked,
                &areas,
                self.diagnostics,
                None,
            );
        };
        let mut unrestored = 0;
        for window_id in plan.candidates {
            let is_parked = parked.contains(&window_id);
            if self
                .core
                .restore_window(window_id, is_parked, &areas, self.diagnostics)
            {
                unrestored += 1;
            }
        }
        unrestored
    }
}

/// The candidates one restore pass works from.
struct RestorePlan {
    /// Candidates in the historical window-id order, so the sequential path
    /// writes in exactly the order it always did.
    candidates: Vec<WindowId>,
    /// Owner of each candidate the inventory could name. A parked window the
    /// inventory missed has no entry and is restored without an application
    /// group.
    pid_of: BTreeMap<WindowId, ProcessId>,
}

/// The wall-clock budget one parallel restore pass was given.
///
/// The budget bounds *starting* new per-window work. A group already inside an
/// Accessibility call cannot be interrupted from safe Rust; that call returns
/// on the adapter's own bound (`MESSAGING_TIMEOUT_SECONDS` / the bounded
/// off-Space scan), so a hung application can overrun the deadline by at most
/// one such call per worker while every other group keeps running. Every
/// window the spent budget leaves unattempted is counted as unrestored and
/// recorded once per group.
#[derive(Clone, Copy)]
struct RestoreDeadline {
    at: Instant,
    started: Instant,
    budget: Duration,
}

impl RestoreDeadline {
    fn new(started: Instant, budget: Duration) -> Self {
        Self {
            at: started + budget,
            started,
            budget,
        }
    }

    fn spent(self) -> bool {
        Instant::now() >= self.at
    }

    /// One record for the windows a spent budget leaves unattempted.
    fn report(
        self,
        diagnostics: &dyn DiagnosticsReporting,
        pid: Option<ProcessId>,
        remaining: usize,
    ) {
        let mut fields = BTreeMap::new();
        if let Some(pid) = pid {
            fields.insert("pid".into(), pid.0.to_string());
        }
        fields.insert("remaining_windows".into(), remaining.to_string());
        fields.insert("deadline_ms".into(), self.budget.as_millis().to_string());
        fields.insert(
            "elapsed_ms".into(),
            self.started.elapsed().as_millis().to_string(),
        );
        diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Error,
            "restore deadline exceeded",
            fields,
            BTreeMap::new(),
        ));
    }
}

/// The per-window work shared by [`RestoreService`] and
/// [`ParallelRestoreService`]: reads, Space scoping, the write protocol and
/// the landing verdict. Only the scheduling above it differs.
struct RestoreCore<'a> {
    desktop: &'a dyn WindowReading,
    displays: &'a dyn DisplayAndSpaceReading,
    writer: &'a dyn WindowWriting,
    attempts: usize,
    settle: Duration,
}

impl<'a> RestoreCore<'a> {
    fn new(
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

    fn with_policy(mut self, attempts: usize, settle: Duration) -> Self {
        self.attempts = attempts.max(1);
        self.settle = settle;
        self
    }

    /// Reads the window inventory, retrying a read that failed because the
    /// shared snapshot was invalidated underneath it.
    ///
    /// Window writes invalidate the snapshot generation, and the restore path
    /// is entered right after the engine stopped the surfaces that write, so a
    /// first read can legitimately answer "the snapshot was invalidated". That
    /// is a missing fact, not an empty inventory: without the retry one quit
    /// printed a clean exit while every parked window stayed offscreen.
    fn enumerate(&self, diagnostics: &dyn DiagnosticsReporting) -> Option<Vec<Window>> {
        let mut last_error = None;
        for attempt in 0..RESTORE_ENUMERATION_ATTEMPTS {
            self.wait_for_snapshot();
            match self
                .desktop
                .windows(WindowFilterOptions::anywhere_any_window(), None)
            {
                Ok(windows) => return Some(windows),
                Err(error) => {
                    last_error = Some(error);
                    if attempt + 1 < RESTORE_ENUMERATION_ATTEMPTS {
                        // Give the snapshot worker a generation boundary to
                        // publish before asking again.
                        thread::sleep(self.settle);
                    }
                }
            }
        }
        if let Some(error) = last_error {
            report_global_error(diagnostics, "restore window enumeration failed", error);
        }
        None
    }

    /// Applies the candidate rule to a readable inventory.
    fn plan(
        &self,
        managed: &[WindowId],
        parked: &BTreeSet<WindowId>,
        areas: &ScreenAreas,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> Option<RestorePlan> {
        let screens = &areas.screens;
        let managed = managed.iter().copied().collect::<BTreeSet<_>>();
        let metadata = self.enumerate(diagnostics)?;
        let by_id = metadata
            .into_iter()
            .map(|window| (window.id, window))
            .collect::<BTreeMap<_, _>>();

        let mut candidates = parked.clone();
        for window in by_id.values() {
            if !managed.contains(&window.id) || window.layer != WindowLayer::Normal {
                continue;
            }
            // The shared snapshot can answer from a generation captured before
            // the park writes, so its `cg_bounds` can still show an onscreen
            // frame for a window the engine has since written offscreen.
            // Candidacy follows the WindowServer frame — the generation-free
            // compositor truth the landing verdict also trusts — and falls
            // back to the snapshot bounds only when the adapter cannot read
            // it. Judging by the snapshot alone dropped an offscreen window
            // from the candidates while quit still reported a clean exit.
            let frame = self
                .desktop
                .window_server_frame(window.id)
                .or(window.cg_bounds);
            if frame.is_some_and(|frame| is_offscreen(frame, screens)) {
                candidates.insert(window.id);
            }
        }

        let pid_of = candidates
            .iter()
            .filter_map(|window_id| by_id.get(window_id).map(|window| (*window_id, window.pid)))
            .collect();
        Some(RestorePlan {
            candidates: candidates.into_iter().collect(),
            pid_of,
        })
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
    fn restore_without_inventory(
        &self,
        parked: &BTreeSet<WindowId>,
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
    /// which is exactly the count [`RestoreService::graceful_restore`]
    /// reports.
    fn restore_window(
        &self,
        window_id: WindowId,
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
            // behind while `unrestored` stayed 0, and `spool quit` printed a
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

    fn screen_areas(&self, diagnostics: &dyn DiagnosticsReporting) -> ScreenAreas {
        let displays = match self.displays.displays() {
            Ok(displays) if !displays.is_empty() => displays,
            Ok(_) => return ScreenAreas::fallback(),
            Err(error) => {
                report_global_error(
                    diagnostics,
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
                        diagnostics,
                        "visible Space inventory unreadable during restore",
                        ReadError::Unavailable("no display reported a current Space".into()),
                    );
                }
                Err(error) => {
                    report_global_error(
                        diagnostics,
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
            displays,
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
        diagnostics: &dyn DiagnosticsReporting,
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
                diagnostics,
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
                diagnostics,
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
            return self.writer.place_off_space_instant(window_id, target, true);
        }
        match self.writer.place_instant(window_id, target, true) {
            Err(WindowWriteError::WindowNotFound(_)) => {
                self.writer.place_off_space_instant(window_id, target, true)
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

    /// The facts the restore decision stands on.
    ///
    /// The shared snapshot carries Accessibility facts only for windows its
    /// generation enumerated, and `AXWindows` is scoped to the displayed
    /// Space's on-screen windows (ADR-0034). A parked, minimized or hidden
    /// window can therefore arrive with `facts: None`, and every AX field at
    /// its default — including `is_minimized == false`, `is_hidden == false`
    /// and `is_movable == false`. Those defaults are a failed read, not the
    /// application's answer (ADR-0032): reading them as facts both skipped
    /// parked windows silently and rewrote the frame of a minimized window.
    ///
    /// When the snapshot cannot describe the window, name it directly:
    /// [`WindowReading::live_window_read_now`] bypasses the snapshot
    /// generation and asks only this window's owner. A direct read that fails
    /// falls back to the snapshot's shape so the caller still attempts the
    /// write and counts a real failure instead of skipping the window.
    fn restore_live_window(&self, window_id: WindowId) -> Option<LiveWindow> {
        let snapshot = self.fresh_live_window(window_id).ok().flatten();
        match snapshot {
            Some(window) if !window.has_accessibility_facts() => {
                match self.desktop.live_window_read_now(window_id) {
                    Ok(Some(read)) => Some(read.live),
                    Ok(None) => None,
                    Err(_) => Some(window),
                }
            }
            other => other,
        }
    }
}

/// One application's restore work.
///
/// `pid` is `None` when the inventory could not name the window's owner; such
/// windows cannot be grouped safely, so they run in their own group and their
/// sequence stays serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreGroup {
    pub pid: Option<ProcessId>,
    pub windows: Vec<WindowId>,
}

/// Splits restore candidates into one ordered group per application.
///
/// Accessibility requests are answered by the target application's main
/// thread. Two windows of the same application therefore serialize no matter
/// how many threads issue them, while two applications proceed independently.
/// Windows inside a group keep ascending window-id order (the sequential
/// order); groups are ordered by pid so the plan is deterministic, with the
/// ungroupable windows last so they cannot delay a real application.
pub fn group_windows_by_pid(
    windows: impl IntoIterator<Item = (WindowId, Option<ProcessId>)>,
) -> Vec<RestoreGroup> {
    let mut by_pid: BTreeMap<Option<ProcessId>, BTreeSet<WindowId>> = BTreeMap::new();
    for (window_id, pid) in windows {
        by_pid.entry(pid).or_default().insert(window_id);
    }
    let mut groups = by_pid
        .into_iter()
        .map(|(pid, windows)| RestoreGroup {
            pid,
            windows: windows.into_iter().collect(),
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|group| (group.pid.is_none(), group.pid));
    groups
}

/// Restore that runs one worker per application.
///
/// The per-window work is the same [`RestoreCore`] the sequential
/// [`RestoreService`] uses; only the scheduling differs. Groups run
/// concurrently, at most [`RESTORE_MAX_PARALLEL_APPS`] at a time, and each
/// group's windows run in order. A group that takes too long is abandoned at
/// the pass deadline: its remaining windows are counted as unrestored and
/// diagnosed once, so one slow application cannot extend the shutdown beyond
/// the deadline or hide behind a clean exit.
///
/// Diagnostics are collected inside each worker and emitted after the workers
/// join, in group order. The sink is therefore never touched concurrently, and
/// a run's lines do not depend on which worker finished first.
pub struct ParallelRestoreService<'a> {
    desktop: &'a (dyn WindowReading + Sync),
    displays: &'a (dyn DisplayAndSpaceReading + Sync),
    writer: &'a (dyn WindowWriting + Sync),
    diagnostics: &'a (dyn DiagnosticsReporting + Sync),
    attempts: usize,
    settle: Duration,
    deadline: Duration,
    max_parallel: usize,
}

impl<'a> ParallelRestoreService<'a> {
    pub fn new(
        desktop: &'a (dyn WindowReading + Sync),
        displays: &'a (dyn DisplayAndSpaceReading + Sync),
        writer: &'a (dyn WindowWriting + Sync),
        diagnostics: &'a (dyn DiagnosticsReporting + Sync),
    ) -> Self {
        Self {
            desktop,
            displays,
            writer,
            diagnostics,
            attempts: RESTORE_ATTEMPTS,
            settle: RESTORE_SETTLE,
            deadline: RESTORE_DEADLINE,
            max_parallel: RESTORE_MAX_PARALLEL_APPS,
        }
    }

    pub fn with_policy(mut self, attempts: usize, settle: Duration) -> Self {
        self.attempts = attempts.max(1);
        self.settle = settle;
        self
    }

    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    pub fn with_max_parallel(mut self, max_parallel: usize) -> Self {
        self.max_parallel = max_parallel.max(1);
        self
    }

    pub fn graceful_restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
        let started = Instant::now();
        let core = self.core();
        let areas = core.screen_areas(self.diagnostics);
        let parked = parked.iter().copied().collect::<BTreeSet<_>>();
        let deadline = RestoreDeadline::new(started, self.deadline);
        let Some(plan) = core.plan(managed, &parked, &areas, self.diagnostics) else {
            // As in the sequential service: the identity-only fallback can
            // still move parked windows, but the unreadable inventory leaves
            // the pass incomplete. One count for the failed read keeps that
            // fact visible to `spool quit` (ADR-0032).
            return 1 + core.restore_without_inventory(
                &parked,
                &areas,
                self.diagnostics,
                Some(deadline),
            );
        };
        let groups = group_windows_by_pid(
            plan.candidates
                .iter()
                .map(|window_id| (*window_id, plan.pid_of.get(window_id).copied())),
        );
        let outcomes = self.run_groups(&groups, &parked, &areas, deadline);
        let mut unrestored = 0;
        for outcome in outcomes {
            for event in outcome.events {
                self.diagnostics.report(event);
            }
            unrestored += outcome.unrestored;
        }
        let mut fields = BTreeMap::new();
        fields.insert("candidates".into(), plan.candidates.len().to_string());
        fields.insert("groups".into(), groups.len().to_string());
        fields.insert("max_parallel".into(), self.max_parallel.to_string());
        fields.insert(
            "elapsed_ms".into(),
            started.elapsed().as_millis().to_string(),
        );
        fields.insert("unrestored".into(), unrestored.to_string());
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Debug,
            "restore ran per application",
            fields,
            BTreeMap::new(),
        ));
        unrestored
    }

    fn core(&self) -> RestoreCore<'_> {
        RestoreCore {
            desktop: self.desktop,
            displays: self.displays,
            writer: self.writer,
            attempts: self.attempts,
            settle: self.settle,
        }
    }

    fn run_groups(
        &self,
        groups: &[RestoreGroup],
        parked: &BTreeSet<WindowId>,
        areas: &ScreenAreas,
        deadline: RestoreDeadline,
    ) -> Vec<GroupRestore> {
        if groups.is_empty() {
            return Vec::new();
        }
        let queue = Mutex::new(groups.iter().enumerate().collect::<VecDeque<_>>());
        let outcomes = Mutex::new(Vec::with_capacity(groups.len()));
        let workers = self.max_parallel.min(groups.len());
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let next = queue
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .pop_front();
                        let Some((index, group)) = next else {
                            break;
                        };
                        let diagnostics = CollectingDiagnostics::new(self.diagnostics);
                        let unrestored =
                            self.restore_group(group, parked, areas, deadline, &diagnostics);
                        outcomes
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(GroupRestore {
                                index,
                                unrestored,
                                events: diagnostics.into_events(),
                            });
                    }
                });
            }
        });
        let mut outcomes = outcomes
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        outcomes.sort_by_key(|outcome| outcome.index);
        outcomes
    }

    fn restore_group(
        &self,
        group: &RestoreGroup,
        parked: &BTreeSet<WindowId>,
        areas: &ScreenAreas,
        deadline: RestoreDeadline,
        diagnostics: &CollectingDiagnostics<'_>,
    ) -> usize {
        let core = self.core();
        let mut unrestored = 0;
        for (position, window_id) in group.windows.iter().enumerate() {
            if deadline.spent() {
                let remaining = group.windows.len() - position;
                deadline.report(diagnostics, group.pid, remaining);
                unrestored += remaining;
                break;
            }
            if core.restore_window(*window_id, parked.contains(window_id), areas, diagnostics) {
                unrestored += 1;
            }
        }
        unrestored
    }
}

struct GroupRestore {
    index: usize,
    unrestored: usize,
    events: Vec<DiagnosticEvent>,
}

/// Per-worker diagnostic buffer.
///
/// The real sink may be shared by several workers, so nothing is written
/// through it until the workers joined. `is_enabled` still asks the real sink,
/// so a level the sink would drop is not buffered as if it were reported.
struct CollectingDiagnostics<'a> {
    sink: &'a (dyn DiagnosticsReporting + Sync),
    events: RefCell<Vec<DiagnosticEvent>>,
}

impl<'a> CollectingDiagnostics<'a> {
    fn new(sink: &'a (dyn DiagnosticsReporting + Sync)) -> Self {
        Self {
            sink,
            events: RefCell::new(Vec::new()),
        }
    }

    fn into_events(self) -> Vec<DiagnosticEvent> {
        self.events.into_inner()
    }
}

impl DiagnosticsReporting for CollectingDiagnostics<'_> {
    fn category(&self) -> crate::DiagnosticCategory {
        self.sink.category()
    }

    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        self.sink.is_enabled(level)
    }

    fn report(&self, event: DiagnosticEvent) {
        self.events.borrow_mut().push(event);
    }
}
fn is_worth_restoring(window: &crate::LiveWindow) -> bool {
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
fn must_leave_alone(window: &crate::LiveWindow) -> bool {
    window.is_minimized || window.is_full_screen || window.is_hidden
}

/// Names the states [`must_leave_alone`] reacted to, for the skip diagnostic.
fn leave_alone_reason(window: &crate::LiveWindow) -> String {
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
    use crate::{
        DisplayId, DisplayInfo, OffscreenCorner, Rect, Size, SpaceId, SpaceInfo, SpaceType,
    };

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

    use super::reanchored_park_frame;
    use crate::layout::calculate_offscreen_rect;

    fn display(id: &str, frame: Rect, current: Option<SpaceId>, active: bool) -> DisplayInfo {
        DisplayInfo {
            id: DisplayId(id.into()),
            frame,
            visible_frame: frame,
            menu_bar_height: 0.0,
            spaces: current.map(|space| {
                vec![SpaceInfo {
                    id: space,
                    kind: SpaceType::UserDesktop,
                }]
            }),
            current_space: current,
            name: id.into(),
            is_active: active,
        }
    }

    fn two_displays() -> Vec<DisplayInfo> {
        vec![
            display(
                "main",
                Rect::new(0.0, 0.0, 1000.0, 800.0),
                Some(SpaceId(7)),
                true,
            ),
            display(
                "second",
                Rect::new(1000.0, 0.0, 1200.0, 900.0),
                Some(SpaceId(9)),
                false,
            ),
        ]
    }

    #[test]
    fn a_parked_frame_on_a_vanished_display_moves_to_the_owner_display_edge() {
        let before = two_displays();
        let parked = calculate_offscreen_rect(
            Size::new(640.0, 480.0),
            before[1].visible_frame,
            OffscreenCorner::BottomRight,
        );
        // Space 9 belongs to the display that appeared, so it is still listed;
        // the frame has to stay on that display's edge.
        let still_two =
            reanchored_park_frame(parked, &before, &[SpaceId(9)], OffscreenCorner::BottomRight);
        assert_eq!(still_two, None, "no topology change, no write");

        // After the unplug only the main display remains. The window's Space 9
        // has no owner any more, so the active display anchors it.
        let after = vec![before[0].clone()];
        let reanchored =
            reanchored_park_frame(parked, &after, &[SpaceId(9)], OffscreenCorner::BottomRight)
                .expect("a parked frame outside every remaining display must be re-anchored");
        assert_eq!(
            reanchored,
            calculate_offscreen_rect(
                Size::new(640.0, 480.0),
                after[0].visible_frame,
                OffscreenCorner::BottomRight
            )
        );
        assert!(
            is_offscreen(reanchored, &[after[0].visible_frame]),
            "the new park frame is outside the remaining display, not inside it"
        );
        assert_eq!(
            reanchored.size, parked.size,
            "re-anchoring keeps the parked size so the restore target is preserved"
        );
    }

    #[test]
    fn a_parked_frame_still_outside_a_current_display_is_left_alone() {
        let displays = two_displays();
        let parked = calculate_offscreen_rect(
            Size::new(400.0, 300.0),
            displays[1].visible_frame,
            OffscreenCorner::BottomRight,
        );
        assert_eq!(
            reanchored_park_frame(
                parked,
                &displays,
                &[SpaceId(9)],
                OffscreenCorner::BottomRight
            ),
            None,
            "a park edge that still belongs to a current display is not rewritten"
        );
    }

    #[test]
    fn the_owner_display_anchors_the_rescue_when_it_still_lists_the_space() {
        // Three displays: drop the middle one. The window's Space belongs to a
        // display that is still present, so it — not the active one — anchors.
        let displays = vec![
            display(
                "main",
                Rect::new(0.0, 0.0, 1000.0, 800.0),
                Some(SpaceId(7)),
                true,
            ),
            display(
                "third",
                Rect::new(4000.0, 0.0, 800.0, 600.0),
                Some(SpaceId(9)),
                false,
            ),
        ];
        let gone = display(
            "second",
            Rect::new(1000.0, 0.0, 1400.0, 900.0),
            Some(SpaceId(8)),
            false,
        );
        let parked = calculate_offscreen_rect(
            Size::new(500.0, 400.0),
            gone.visible_frame,
            OffscreenCorner::Right,
        );
        let reanchored =
            reanchored_park_frame(parked, &displays, &[SpaceId(9)], OffscreenCorner::Right)
                .expect("the window was parked on the gone display");
        assert_eq!(
            reanchored.origin,
            crate::Point::new(
                displays[1].visible_frame.origin.x + displays[1].visible_frame.size.width - 1.0,
                displays[1].visible_frame.origin.y + displays[1].visible_frame.size.height / 2.0
                    - 200.0
            ),
            "the owner display wins over the active display (ADR-0035)"
        );
    }

    #[test]
    fn no_display_to_anchor_to_leaves_the_park_frame_alone() {
        let deserted = vec![display(
            "second",
            Rect::new(1000.0, 0.0, 1200.0, 900.0),
            None,
            false,
        )];
        let parked = calculate_offscreen_rect(
            Size::new(400.0, 300.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            OffscreenCorner::BottomRight,
        );
        assert_eq!(
            reanchored_park_frame(
                parked,
                &deserted,
                &[SpaceId(9)],
                OffscreenCorner::BottomRight
            ),
            None,
            "with no display there is no active one to fall back to"
        );
        assert_eq!(
            reanchored_park_frame(parked, &[], &[SpaceId(9)], OffscreenCorner::BottomRight),
            None,
            "an empty inventory is not an anchor"
        );
    }

    use super::{ParallelRestoreService, RestoreGroup, RestoreService, group_windows_by_pid};
    use crate::{
        DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, LiveWindow,
        Point, ProcessId, ReadError, Window, WindowFilterOptions, WindowId, WindowLayer,
        WindowLimits, WindowReading, WindowWriteError, WindowWriting,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::Duration;

    const VISIBLE: Rect = Rect::new(0.0, 25.0, 1000.0, 700.0);
    const OFFSCREEN: Rect = Rect::new(2000.0, 100.0, 500.0, 400.0);

    #[test]
    fn candidates_group_by_application_with_windows_in_order() {
        let groups = group_windows_by_pid([
            (WindowId(5), Some(ProcessId(9))),
            (WindowId(2), Some(ProcessId(3))),
            (WindowId(7), Some(ProcessId(3))),
            (WindowId(4), None),
        ]);
        assert_eq!(
            groups,
            vec![
                RestoreGroup {
                    pid: Some(ProcessId(3)),
                    windows: vec![WindowId(2), WindowId(7)],
                },
                RestoreGroup {
                    pid: Some(ProcessId(9)),
                    windows: vec![WindowId(5)],
                },
                RestoreGroup {
                    pid: None,
                    windows: vec![WindowId(4)],
                },
            ],
            "groups are ordered by pid, windows ascending, unknown owners last"
        );
    }

    #[test]
    fn grouping_an_empty_plan_has_no_groups() {
        assert!(group_windows_by_pid([]).is_empty());
    }

    /// What one fake write saw.
    #[derive(Debug)]
    struct WriteRecord {
        window: WindowId,
        pid: ProcessId,
        thread: thread::ThreadId,
    }

    #[derive(Default)]
    struct FakeWorld {
        windows: Vec<Window>,
        frames: BTreeMap<WindowId, Rect>,
        spaces: BTreeMap<WindowId, Vec<SpaceId>>,
        /// Overrides the default single fake display when a test needs a
        /// multi-display topology.
        displays: Option<Vec<DisplayInfo>>,
        writes: Vec<WriteRecord>,
        refused: BTreeSet<WindowId>,
        fail_enumerations: usize,
        /// Windows whose live read reports the application keeping them out
        /// of the way (minimized), for the leave-alone boundary.
        minimized: BTreeSet<WindowId>,
        /// Windows whose live read reports `is_movable == false` while still
        /// carrying Accessibility facts.
        immovable: BTreeSet<WindowId>,
        /// Windows whose live read answers `Ok(None)`, as when the inventory
        /// lists a window its Accessibility element cannot describe.
        unreadable: BTreeSet<WindowId>,
        /// Writes in flight per application, to detect same-app overlap.
        active_by_pid: BTreeMap<ProcessId, usize>,
        /// Writes in flight across all applications, to detect overlap.
        active_total: usize,
        same_app_overlaps: usize,
        cross_app_overlaps: usize,
        /// Windows whose write call models a slow application.
        slow: BTreeMap<WindowId, Duration>,
    }

    fn pid_of(world: &FakeWorld, window_id: WindowId) -> ProcessId {
        world
            .windows
            .iter()
            .find(|window| window.id == window_id)
            .map(|window| window.pid)
            .unwrap_or(ProcessId(-1))
    }

    #[derive(Default)]
    struct RendezvousState {
        arrived: BTreeSet<ProcessId>,
        timeouts: usize,
    }

    /// Makes the first write of every application wait until every application
    /// has arrived. A concurrent restore always passes; a sequential one times
    /// out, which is what makes the overlap assertion deterministic.
    #[derive(Clone)]
    struct Rendezvous {
        state: Arc<(Mutex<RendezvousState>, Condvar)>,
        expected: usize,
    }

    impl Rendezvous {
        fn new(expected: usize) -> Self {
            Self {
                state: Arc::new((Mutex::new(RendezvousState::default()), Condvar::new())),
                expected,
            }
        }

        fn arrive(&self, pid: ProcessId) {
            if self.expected < 2 {
                return;
            }
            let (lock, condvar) = &*self.state;
            let mut state = lock.lock().unwrap();
            if state.arrived.contains(&pid) {
                return;
            }
            state.arrived.insert(pid);
            condvar.notify_all();
            let (mut state, timed_out) = condvar
                .wait_timeout_while(state, Duration::from_secs(2), |state| {
                    state.arrived.len() < self.expected
                })
                .unwrap();
            if timed_out.timed_out() && state.arrived.len() < self.expected {
                state.timeouts += 1;
            }
        }

        fn arrived(&self) -> usize {
            self.state.0.lock().unwrap().arrived.len()
        }

        fn timeouts(&self) -> usize {
            self.state.0.lock().unwrap().timeouts
        }
    }

    #[derive(Clone)]
    struct FakeDesktop(Arc<Mutex<FakeWorld>>);

    #[derive(Clone)]
    struct FakeWriter {
        world: Arc<Mutex<FakeWorld>>,
        rendezvous: Rendezvous,
    }

    #[derive(Clone, Default)]
    struct FakeDiagnostics(Arc<Mutex<Vec<DiagnosticEvent>>>);

    impl FakeDiagnostics {
        fn events(&self) -> Vec<DiagnosticEvent> {
            self.0.lock().unwrap().clone()
        }
    }

    impl DiagnosticsReporting for FakeDiagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn window(id: u32, pid: i32, cg_bounds: Rect) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: Some(format!("app-{pid}")),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(cg_bounds),
        }
    }

    fn live(window: &Window, frame: Option<Rect>) -> LiveWindow {
        LiveWindow {
            window: window.clone(),
            frame,
            title: Some(format!("window {}", window.id.0)),
            subrole: Some("StandardWindow".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn fake(
        windows: &[(u32, i32)],
        refused: &[u32],
        fail_enumerations: usize,
        expected_pids: usize,
    ) -> (FakeDesktop, FakeWriter, FakeDiagnostics, Rendezvous) {
        let world = Arc::new(Mutex::new(FakeWorld {
            windows: windows
                .iter()
                .map(|(id, pid)| window(*id, *pid, OFFSCREEN))
                .collect(),
            ..FakeWorld::default()
        }));
        {
            let mut world = world.lock().unwrap();
            for (id, _) in windows {
                world.frames.insert(WindowId(*id), OFFSCREEN);
                world.spaces.insert(WindowId(*id), vec![SpaceId(1)]);
            }
            world.fail_enumerations = fail_enumerations;
            for id in refused {
                world.refused.insert(WindowId(*id));
            }
        }
        let rendezvous = Rendezvous::new(expected_pids);
        (
            FakeDesktop(Arc::clone(&world)),
            FakeWriter {
                world,
                rendezvous: rendezvous.clone(),
            },
            FakeDiagnostics::default(),
            rendezvous,
        )
    }

    impl WindowReading for FakeDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            let mut world = self.0.lock().unwrap();
            if world.fail_enumerations > 0 {
                world.fail_enumerations -= 1;
                return Err(ReadError::Unavailable(
                    "AX window snapshot was invalidated".into(),
                ));
            }
            Ok(world.windows.clone())
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            let world = self.0.lock().unwrap();
            if world.unreadable.contains(&window_id) {
                return Ok(None);
            }
            Ok(world
                .windows
                .iter()
                .find(|window| window.id == window_id)
                .map(|window| {
                    let mut live = live(window, world.frames.get(&window_id).copied());
                    if world.minimized.contains(&window_id) {
                        live.is_minimized = true;
                    }
                    if world.immovable.contains(&window_id) {
                        live.is_movable = false;
                    }
                    live
                }))
        }

        fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
            Ok(WindowLimits::unconstrained())
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }

        fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
            self.0.lock().unwrap().frames.get(&window_id).copied()
        }
    }

    impl DisplayAndSpaceReading for FakeDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            if let Some(displays) = self.0.lock().unwrap().displays.clone() {
                return Ok(displays);
            }
            Ok(vec![DisplayInfo {
                id: DisplayId("fake".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: VISIBLE,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(1),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(1)),
                name: "Fake".into(),
                is_active: true,
            }])
        }

        fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![SpaceId(1)]))
        }

        fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
            Ok(Some(25.0))
        }

        fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(self.0.lock().unwrap().spaces.get(&window_id).cloned())
        }
    }

    impl WindowWriting for FakeWriter {
        fn place(
            &self,
            window_id: WindowId,
            frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            let slow = self.world.lock().unwrap().slow.get(&window_id).copied();
            if let Some(duration) = slow {
                // Models an application whose main thread takes this long to
                // answer. The lock is released first, exactly like a real AX
                // call: other applications must keep running.
                thread::sleep(duration);
            }
            let pid = {
                let mut world = self.world.lock().unwrap();
                // A write counts as in flight from the moment it enters the
                // port, so the rendezvous below is observed as overlap.
                let pid = pid_of(&world, window_id);
                *world.active_by_pid.entry(pid).or_default() += 1;
                world.active_total += 1;
                if world.active_by_pid[&pid] > 1 {
                    world.same_app_overlaps += 1;
                }
                if world.active_total > 1 {
                    world.cross_app_overlaps += 1;
                }
                world.writes.push(WriteRecord {
                    window: window_id,
                    pid,
                    thread: thread::current().id(),
                });
                pid
            };
            self.rendezvous.arrive(pid);
            let mut world = self.world.lock().unwrap();
            let refused = world.refused.contains(&window_id);
            if !refused {
                world.frames.insert(window_id, frame);
            }
            *world.active_by_pid.get_mut(&pid).unwrap() -= 1;
            world.active_total -= 1;
            if refused {
                Err(WindowWriteError::Platform("synthetic refusal".into()))
            } else {
                Ok(())
            }
        }

        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }

        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
    }

    fn managed_and_parked(windows: &[(u32, i32)]) -> (Vec<WindowId>, Vec<WindowId>) {
        let ids = windows
            .iter()
            .map(|(id, _)| WindowId(*id))
            .collect::<Vec<_>>();
        (ids.clone(), ids)
    }

    /// One failed restore per refused window, in deterministic order.
    fn failed_windows(events: &[DiagnosticEvent]) -> Vec<String> {
        events
            .iter()
            .filter(|event| event.message == "window write refused")
            .filter_map(|event| event.fields.get("window").cloned())
            .collect()
    }

    /// A candidate the application keeps out of the way is not written — not
    /// even when it is this engine's own parked window that Accessibility
    /// describes as minimized — but the skip is no longer silent: it is
    /// diagnosed and counted, so `spool quit` cannot print a clean exit while
    /// a candidate window stays where it was (ADR-0032 — a skipped write is
    /// not a success).
    #[test]
    fn a_window_the_application_keeps_out_of_the_way_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().minimized.insert(WindowId(10));
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
        assert!(
            diagnostics.events().iter().any(|event| {
                event.level == super::DiagnosticLevel::Error
                    && event.message
                        == "window restore skipped: the application keeps the window out of the way"
                    && event.fields.get("window").map(String::as_str) == Some("10")
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the window is still not written"
        );
    }

    /// A readable AX element that says `is_movable == false` leaves the write
    /// to the application, but the candidate still stays where it was — so
    /// the skip is diagnosed and counted instead of reported as a clean quit.
    #[test]
    fn a_window_the_application_refuses_to_move_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().immovable.insert(WindowId(10));
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 1, "a skipped candidate is not a restored one");
        assert!(
            diagnostics.events().iter().any(|event| {
                event.message
                    == "window restore skipped: the application reports the window immovable"
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the window is still not written"
        );
    }

    /// A non-parked candidate whose live reads both answer nothing stays
    /// where it was — a missing fact, not "nothing left to restore" (the same
    /// rule the unreadable-inventory fallback follows) — so the skip is
    /// diagnosed and counted instead of reported as a clean quit.
    #[test]
    fn a_candidate_no_live_read_can_describe_is_counted_not_skipped() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop.0.lock().unwrap().unreadable.insert(WindowId(10));
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(
            unrestored, 1,
            "an unreadable candidate is not a restored one"
        );
        assert!(
            diagnostics.events().iter().any(|event| {
                event.message == "window restore skipped: the window could not be read"
            }),
            "the skip names the window instead of staying silent"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "nothing was attempted for a window that cannot be read"
        );
    }

    #[test]
    fn parallel_restore_runs_one_application_at_a_time_and_overlaps_different_ones() {
        // Two applications, two windows each: the same app must stay serial,
        // different apps must be able to overlap.
        let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
        let (desktop, writer, diagnostics, rendezvous) = fake(&windows, &[], 0, 2);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 0);
        assert_eq!(
            rendezvous.arrived(),
            2,
            "both applications reached their first write at the same time"
        );
        assert_eq!(
            rendezvous.timeouts(),
            0,
            "a sequential restore would have timed out here"
        );

        let world = desktop.0.lock().unwrap();
        assert_eq!(
            world.writes.len(),
            4,
            "every window is written exactly once"
        );
        assert_eq!(
            world.same_app_overlaps, 0,
            "two writes of one application must never be in flight together"
        );
        assert!(
            world.cross_app_overlaps > 0,
            "writes of different applications must be able to overlap"
        );
        let threads_by_pid = |pid: ProcessId| {
            let mut threads = world
                .writes
                .iter()
                .filter(|write| write.pid == pid)
                .map(|write| write.thread)
                .collect::<Vec<_>>();
            threads.dedup();
            threads
        };
        let first_app_threads = threads_by_pid(ProcessId(1));
        let second_app_threads = threads_by_pid(ProcessId(2));
        assert_eq!(
            first_app_threads.len(),
            1,
            "one application is restored by one worker, in order"
        );
        assert_eq!(second_app_threads.len(), 1);
        assert_ne!(
            first_app_threads[0], second_app_threads[0],
            "different applications are restored by different workers"
        );
        let windows_by_pid = |pid: ProcessId| {
            world
                .writes
                .iter()
                .filter(|write| write.pid == pid)
                .map(|write| write.window)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            windows_by_pid(ProcessId(1)),
            vec![WindowId(10), WindowId(11)],
            "one application's windows keep their order inside the group"
        );
        assert_eq!(
            windows_by_pid(ProcessId(2)),
            vec![WindowId(20), WindowId(21)]
        );
        assert!(
            world
                .frames
                .values()
                .all(|frame| super::frame_is_visible(*frame, &[VISIBLE])),
            "every window landed on screen"
        );
        let summary = diagnostics
            .events()
            .into_iter()
            .find(|event| event.message == "restore ran per application")
            .expect("the pass records that it ran per application");
        assert_eq!(summary.fields.get("groups").map(String::as_str), Some("2"));
        assert_eq!(
            summary.fields.get("max_parallel").map(String::as_str),
            Some("8")
        );
    }

    #[test]
    fn parallel_restore_emits_diagnostics_in_application_then_window_order() {
        let windows = [(10, 1), (11, 1), (20, 2), (21, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[11, 21], 0, 2);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 2, "the refused windows are counted");
        assert_eq!(
            failed_windows(&diagnostics.events()),
            vec!["11".to_string(), "21".to_string()],
            "one group's lines are emitted together, in pid order, whatever order the workers finished"
        );
    }

    #[test]
    fn parallel_restore_counts_every_window_when_the_deadline_is_already_spent() {
        let windows = [(10, 1), (11, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "windows left behind by the deadline are unrestored, not success"
        );
        let deadline_events = diagnostics
            .events()
            .into_iter()
            .filter(|event| event.message == "restore deadline exceeded")
            .collect::<Vec<_>>();
        assert_eq!(deadline_events.len(), 2, "one record per application group");
        assert!(
            diagnostics.events().iter().all(|event| {
                event.message != "restore deadline exceeded"
                    || event
                        .fields
                        .get("remaining_windows")
                        .is_some_and(|value| value.parse::<usize>().unwrap_or(0) > 0)
            }),
            "the record names how many windows were not attempted"
        );
    }

    #[test]
    fn restore_retries_an_inventory_read_invalidated_by_the_snapshot() {
        let windows = [(10, 1), (11, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 2, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(unrestored, 0);
        assert!(
            !diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "a retry that succeeds is not a failure"
        );
        assert!(
            desktop
                .0
                .lock()
                .unwrap()
                .frames
                .values()
                .all(|frame| super::frame_is_visible(*frame, &[VISIBLE]))
        );
    }

    /// The shared snapshot can answer from a generation captured before the
    /// park writes, so its `cg_bounds` can still show an onscreen frame for a
    /// window the engine has since written offscreen. Candidacy follows the
    /// WindowServer frame — the generation-free compositor truth the landing
    /// verdict already trusts — not the snapshot, or the pass reports a clean
    /// quit while the window stays parked offscreen.
    #[test]
    fn a_stale_snapshot_cg_frame_does_not_hide_an_offscreen_window_from_the_plan() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        {
            let mut world = desktop.0.lock().unwrap();
            // The snapshot generation predates the write that parked the
            // window: its cg_bounds still show the frame the WindowServer has
            // since replaced with the parked one.
            world.windows[0].cg_bounds = Some(VISIBLE);
            world.frames.insert(WindowId(10), OFFSCREEN);
        }
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 0);
        assert_eq!(
            desktop.0.lock().unwrap().writes.len(),
            1,
            "the offscreen window is a candidate even though the snapshot still shows it on screen"
        );
        let frame = desktop.0.lock().unwrap().frames[&WindowId(10)];
        assert!(
            super::frame_is_visible(frame, &[VISIBLE]),
            "the window the snapshot wrongly called onscreen is restored: {frame:?}"
        );
    }

    /// The restore target comes from the same ownership rule as presentation
    /// and the dump (ADR-0035). `left` merely lists the window's background
    /// Space; `right` shows it. The deleted "first display that lists it"
    /// scan centred this window on `left`.
    #[test]
    fn a_background_space_restores_onto_the_display_that_owns_it() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        let left = Rect::new(0.0, 25.0, 1000.0, 700.0);
        let right = Rect::new(1000.0, 25.0, 1200.0, 800.0);
        {
            let mut world = desktop.0.lock().unwrap();
            world.spaces.insert(WindowId(10), vec![SpaceId(2)]);
            // The default fake frame overlaps the right display; move it well
            // past both so the restore pass sees an offscreen window.
            let far_away = Rect::new(2600.0, 100.0, 500.0, 400.0);
            world.windows[0].cg_bounds = Some(far_away);
            world.frames.insert(WindowId(10), far_away);
            world.displays = Some(vec![
                DisplayInfo {
                    id: DisplayId("left".into()),
                    frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                    visible_frame: left,
                    menu_bar_height: 25.0,
                    spaces: Some(vec![
                        SpaceInfo {
                            id: SpaceId(1),
                            kind: SpaceType::UserDesktop,
                        },
                        SpaceInfo {
                            id: SpaceId(2),
                            kind: SpaceType::UserDesktop,
                        },
                    ]),
                    current_space: Some(SpaceId(1)),
                    name: "Left".into(),
                    is_active: false,
                },
                DisplayInfo {
                    id: DisplayId("right".into()),
                    frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                    visible_frame: right,
                    menu_bar_height: 25.0,
                    spaces: Some(vec![SpaceInfo {
                        id: SpaceId(2),
                        kind: SpaceType::UserDesktop,
                    }]),
                    current_space: Some(SpaceId(2)),
                    name: "Right".into(),
                    is_active: true,
                },
            ]);
        }
        let managed = vec![WindowId(10)];

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert_eq!(unrestored, 0);
        let frame = desktop.0.lock().unwrap().frames[&WindowId(10)];
        assert_eq!(frame, centered(super::RESTORE_SIZE, right));
        assert!(
            !super::frame_is_visible(frame, &[left]),
            "the window is not restored onto the display that only lists its Space: {frame:?}"
        );
    }

    #[test]
    fn an_unreadable_inventory_still_restores_parked_windows_and_counts_failures() {
        // More failures than retries: the inventory never becomes readable.
        let windows = [(10, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[10, 20], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "the failed inventory read counts too: every refused parked window plus one incomplete pass"
        );
        assert_eq!(
            desktop.0.lock().unwrap().writes.len(),
            2,
            "the engine's own parked windows are still attempted without the inventory"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is still diagnosed"
        );
    }

    #[test]
    fn an_unreadable_inventory_can_still_restore_parked_windows_cleanly() {
        let windows = [(10, 1)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 1,
            "the parked window landed, but the unreadable inventory is still one unfinished pass"
        );
        assert!(super::frame_is_visible(
            desktop.0.lock().unwrap().frames[&WindowId(10)],
            &[VISIBLE]
        ));
    }

    /// A pass that could not enumerate cannot claim it restored everything:
    /// managed windows may still be offscreen and unknown to the pass, and a
    /// parked window that "landed" is only a readback, not a complete plan.
    /// The failed read itself must therefore count toward `unrestored`, even
    /// when no parked window was refused (ADR-0032 — a failed read is not
    /// "nothing left to restore").
    #[test]
    fn an_unreadable_inventory_is_never_a_clean_restore_pass() {
        let windows = [(10, 1), (20, 2), (30, 3)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, _) = managed_and_parked(&windows);

        let unrestored = RestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert!(
            unrestored > 0,
            "a pass with an unreadable inventory must not report a clean quit: {unrestored}"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is diagnosed"
        );
    }

    #[test]
    fn an_unreadable_inventory_is_never_a_clean_parallel_restore_pass() {
        let windows = [(10, 1), (20, 2), (30, 3)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 3);
        let (managed, _) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .graceful_restore(&managed, &[]);

        assert!(
            unrestored > 0,
            "a parallel pass with an unreadable inventory must not report a clean quit: {unrestored}"
        );
        assert!(
            diagnostics
                .events()
                .iter()
                .any(|event| event.message == "restore window enumeration failed"),
            "the read failure is diagnosed"
        );
    }

    #[test]
    fn a_slow_application_does_not_hold_up_other_groups_and_loses_only_its_remaining_windows() {
        let windows = [(10, 1), (11, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 0, 1);
        desktop
            .0
            .lock()
            .unwrap()
            .slow
            .insert(WindowId(10), Duration::from_millis(900));
        let (managed, parked) = managed_and_parked(&windows);

        let started = std::time::Instant::now();
        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::from_millis(300))
            .graceful_restore(&managed, &parked);
        let elapsed = started.elapsed();

        assert_eq!(
            unrestored, 1,
            "only the window the spent budget left unattempted is counted"
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "the pass waits for the slow call, not for the group"
        );
        let world = desktop.0.lock().unwrap();
        assert!(
            super::frame_is_visible(world.frames[&WindowId(20)], &[VISIBLE]),
            "the other application finished while the slow one was in flight"
        );
        assert!(
            super::frame_is_visible(world.frames[&WindowId(10)], &[VISIBLE]),
            "the slow write that was already in flight still lands"
        );
        assert_eq!(
            world.frames[&WindowId(11)],
            OFFSCREEN,
            "no new window starts after the deadline"
        );
        assert!(
            !world
                .writes
                .iter()
                .any(|write| write.window == WindowId(11)),
            "the unattempted window has no write"
        );
        drop(world);

        let deadline_events = diagnostics
            .events()
            .into_iter()
            .filter(|event| event.message == "restore deadline exceeded")
            .collect::<Vec<_>>();
        assert_eq!(deadline_events.len(), 1, "one record for the slow group");
        assert_eq!(
            deadline_events[0]
                .fields
                .get("remaining_windows")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            deadline_events[0].fields.get("pid").map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn an_unreadable_inventory_stops_at_the_pass_deadline_too() {
        let windows = [(10, 1), (20, 2)];
        let (desktop, writer, diagnostics, _) = fake(&windows, &[], 10, 1);
        let (managed, parked) = managed_and_parked(&windows);

        let unrestored = ParallelRestoreService::new(&desktop, &desktop, &writer, &diagnostics)
            .with_policy(1, Duration::ZERO)
            .with_deadline(Duration::ZERO)
            .graceful_restore(&managed, &parked);

        assert_eq!(
            unrestored, 3,
            "the no-inventory fallback counts the two unattempted windows plus the failed read"
        );
        assert!(
            desktop.0.lock().unwrap().writes.is_empty(),
            "the fallback starts no work after the deadline"
        );
        let events = diagnostics.events();
        let deadline = events
            .iter()
            .find(|event| event.message == "restore deadline exceeded")
            .expect("the fallback reports the spent budget");
        assert_eq!(
            deadline.fields.get("remaining_windows").map(String::as_str),
            Some("2")
        );
        assert!(
            !deadline.fields.contains_key("pid"),
            "the no-inventory path cannot name an application group"
        );
    }
}
