use super::core::{RestoreCore, SpaceScope};
use super::diagnostics::report_window_error;
use super::geometry::{centered, is_offscreen};
use super::standalone::StandaloneRescue;
use super::types::{RESCUE_SIZE, RescueOutcome};
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading,
    LogicalWindowId, ReadError, WindowFilterOptions, WindowReading, WindowWriting,
    ids::legacy_surface_to_logical,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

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
    pub fn orphan_rescue(&self, parked: impl Fn(LogicalWindowId) -> bool) -> RescueOutcome {
        self.try_orphan_rescue(parked)
            .unwrap_or_else(|_| RescueOutcome::new(0, 0, 0, 0))
    }

    /// [`Self::orphan_rescue`] that answers the enumeration failure instead
    /// of folding it into an empty outcome: a daemon without Accessibility
    /// permission must report "could not read any window", not "nothing to
    /// rescue" (ADR-0032 — a failed read is not "no change").
    pub fn try_orphan_rescue(
        &self,
        parked: impl Fn(LogicalWindowId) -> bool,
    ) -> Result<RescueOutcome, ReadError> {
        let areas = self.core.screen_areas(self.diagnostics);
        let screens = &areas.screens;
        self.core.wait_for_snapshot();
        let windows = self.core.windows_for_rescue(
            WindowFilterOptions::standard_visible(),
            "rescue window enumeration failed",
            self.diagnostics,
        )?;

        let mut readable = 0;
        let mut offscreen = 0;
        let mut moved = 0;

        for metadata in &windows {
            let live = match self
                .core
                .fresh_live_window(legacy_surface_to_logical(metadata.id))
            {
                Ok(Some(live)) => live,
                Ok(None) => {
                    report_window_error(
                        self.diagnostics,
                        "window frame unreadable during rescue",
                        legacy_surface_to_logical(metadata.id),
                        "window disappeared before its frame was read".into(),
                        None,
                    );
                    continue;
                }
                Err(error) => {
                    report_window_error(
                        self.diagnostics,
                        "window frame unreadable during rescue",
                        legacy_surface_to_logical(metadata.id),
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
                    legacy_surface_to_logical(metadata.id),
                    "Accessibility returned no frame".into(),
                    live.title.as_deref(),
                );
                continue;
            };
            readable += 1;

            if parked(legacy_surface_to_logical(metadata.id)) {
                continue;
            }
            if !is_offscreen(frame, screens) {
                continue;
            }
            let (spaces, on_visible_space) = match self.core.space_scope(
                legacy_surface_to_logical(metadata.id),
                &areas.visible_spaces,
            ) {
                SpaceScope::Readable { spaces, visible } => (spaces, visible),
                SpaceScope::Unreadable(Some(reason)) => {
                    report_window_error(
                        self.diagnostics,
                        "window Space unreadable during rescue",
                        legacy_surface_to_logical(metadata.id),
                        reason,
                        live.title.as_deref(),
                    );
                    continue;
                }
                SpaceScope::Unreadable(None) => continue,
            };

            offscreen += 1;
            let mut fields = BTreeMap::new();
            fields.insert(
                "window".into(),
                legacy_surface_to_logical(metadata.id).0.to_string(),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "window rescued from offscreen",
                fields,
                BTreeMap::new(),
            ));
            let rescue_rect = centered(RESCUE_SIZE, areas.target_for(&spaces));
            if self.core.place(
                legacy_surface_to_logical(metadata.id),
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

        Ok(RescueOutcome::new(
            windows.len(),
            readable,
            offscreen,
            moved,
        ))
    }

    /// Rescue every offscreen standard window of every Space without an
    /// engine behind it: nothing is parked, so every candidate is an orphan.
    /// Slat's own surfaces are not candidates, and a window its application
    /// keeps out of the way (minimized, hidden, full screen, immovable) is
    /// left alone with an `Info` diagnostic rather than counted as a failure.
    ///
    /// The enumeration failure is answered: without Accessibility permission
    /// the caller must report "could not read any window", not "nothing to
    /// rescue" (ADR-0032).
    pub fn standalone_rescue(&self) -> Result<RescueOutcome, ReadError> {
        StandaloneRescue {
            core: &self.core,
            diagnostics: self.diagnostics,
        }
        .rescue()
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
    pub fn graceful_restore(
        &self,
        managed: &[LogicalWindowId],
        parked: &[LogicalWindowId],
    ) -> usize {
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
