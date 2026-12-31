use super::super::diagnostics::report_global_error;
use super::super::geometry::is_offscreen;
use super::super::types::RESTORE_ENUMERATION_ATTEMPTS;
use super::RestoreCore;
use crate::legacy::owner_display_for_any;
use crate::legacy::{
    DiagnosticsReporting, DisplayInfo, LogicalWindowId, ProcessId, ReadError, Rect, SpaceId,
    Window, WindowFilterOptions, WindowLayer,
    ids::{legacy_logical_to_surface, legacy_surface_to_logical},
};
use std::collections::{BTreeMap, BTreeSet};
use std::thread;

const FALLBACK_SCREEN: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);

/// The display and Space inventory one rescue or restore pass works from.
pub(in crate::legacy::restore) struct ScreenAreas {
    pub(in crate::legacy::restore) screens: Vec<Rect>,
    /// The display inventory, so a window of a background Space is restored
    /// onto the display that owns its Space (ADR-0035) rather than onto the
    /// active one.
    pub(in crate::legacy::restore) displays: Vec<DisplayInfo>,
    pub(in crate::legacy::restore) target: Rect,
    /// Every Space a display currently shows. `None` means the Space inventory
    /// could not be read; ADR-0032 forbids reading that as "no window is in a
    /// visible Space", so callers must stop moving windows instead.
    pub(in crate::legacy::restore) visible_spaces: Option<BTreeSet<SpaceId>>,
}

/// What the live Space membership says about moving one window right now.
pub(in crate::legacy::restore) enum SpaceScope {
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
    pub(in crate::legacy::restore) fn target_for(&self, spaces: &[SpaceId]) -> Rect {
        owner_display_for_any(&self.displays, spaces)
            .map_or(self.target, |display| display.visible_frame)
    }
}

/// The candidates one restore pass works from.
pub(in crate::legacy::restore) struct RestorePlan {
    /// Candidates in the historical window-id order, so the sequential path
    /// writes in exactly the order it always did.
    pub(in crate::legacy::restore) candidates: Vec<LogicalWindowId>,
    /// Owner of each candidate the inventory could name. A parked window the
    /// inventory missed has no entry and is restored without an application
    /// group.
    pub(in crate::legacy::restore) pid_of: BTreeMap<LogicalWindowId, ProcessId>,
}

impl<'a> RestoreCore<'a> {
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
                        // publish before asking again. Bounded IO readback
                        // wait (C-group), not a self-scheduled timer.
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

    /// One rescue inventory read: a failure is diagnosed once and returned, so
    /// the caller can answer it instead of reporting an empty pass.
    pub(in crate::legacy::restore) fn windows_for_rescue(
        &self,
        filter: WindowFilterOptions,
        failure_message: &str,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> Result<Vec<Window>, ReadError> {
        match self.desktop.windows(filter, None) {
            Ok(windows) => Ok(windows),
            Err(error) => {
                report_global_error(diagnostics, failure_message, error.clone());
                Err(error)
            }
        }
    }

    /// Applies the candidate rule to a readable inventory.
    pub(in crate::legacy::restore) fn plan(
        &self,
        managed: &[LogicalWindowId],
        parked: &BTreeSet<LogicalWindowId>,
        areas: &ScreenAreas,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> Option<RestorePlan> {
        let screens = &areas.screens;
        let managed = managed.iter().copied().collect::<BTreeSet<_>>();
        let metadata = self.enumerate(diagnostics)?;
        let by_id = metadata
            .into_iter()
            .map(|window| (legacy_surface_to_logical(window.id), window))
            .collect::<BTreeMap<_, _>>();

        let mut candidates = parked.clone();
        for (window_id, window) in &by_id {
            if !managed.contains(window_id) || window.layer != WindowLayer::Normal {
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
                candidates.insert(*window_id);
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

    pub(in crate::legacy::restore) fn screen_areas(
        &self,
        diagnostics: &dyn DiagnosticsReporting,
    ) -> ScreenAreas {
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
    pub(in crate::legacy::restore) fn space_scope(
        &self,
        window_id: LogicalWindowId,
        visible_spaces: &Option<BTreeSet<SpaceId>>,
    ) -> SpaceScope {
        let Some(visible) = visible_spaces else {
            // The pass already diagnosed the unreadable inventory once.
            return SpaceScope::Unreadable(None);
        };
        match self
            .displays
            .spaces_of_window(legacy_logical_to_surface(window_id))
        {
            Ok(Some(spaces)) => SpaceScope::Readable {
                visible: spaces.iter().any(|space| visible.contains(space)),
                spaces,
            },
            Ok(None) => SpaceScope::Unreadable(Some("Space membership unavailable".into())),
            Err(error) => SpaceScope::Unreadable(Some(error.to_string())),
        }
    }
}
