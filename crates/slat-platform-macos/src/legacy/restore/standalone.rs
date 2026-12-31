//! The engine-free rescue the standalone CLI runs: every standard window of
//! every Space is a candidate, Slat's own surfaces are not, and a window
//! whose application keeps it out of the way is left alone.

use super::core::{RestoreCore, SpaceScope, is_worth_restoring, leave_alone_reason};
use super::diagnostics::{report_window_error, report_window_event};
use super::geometry::{centered, is_offscreen};
use super::types::{RESCUE_SIZE, RescueOutcome};
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, ReadError, Window,
    WindowFilterOptions, ids::legacy_surface_to_logical,
};
use std::collections::BTreeMap;

const SKIPPED_MESSAGE: &str =
    "standalone rescue skipped: the application keeps the window off screen";

/// `RestoreService::standalone_rescue` over the same ports. Kept in its own
/// module so the engine-backed rescue in `service.rs` stays readable.
pub(in crate::legacy::restore) struct StandaloneRescue<'a> {
    pub(in crate::legacy::restore) core: &'a RestoreCore<'a>,
    pub(in crate::legacy::restore) diagnostics: &'a dyn DiagnosticsReporting,
}

/// Whether a window belongs to Slat itself. The standalone rescue must not
/// move Slat's own stand-in surfaces back on screen.
pub(in crate::legacy::restore) fn is_slat_owned_window(window: &Window) -> bool {
    window.app_name.as_deref().is_some_and(|name| {
        let name = name.trim().to_ascii_lowercase();
        matches!(name.as_str(), "slat" | "slatapp" | "slat app")
    })
}

impl StandaloneRescue<'_> {
    /// The port-level parts `RestoreService::standalone_rescue` is made of,
    /// so the service stays a thin constructor over them.
    pub(in crate::legacy::restore) fn enumerate(
        &self,
    ) -> Result<(super::core::ScreenAreas, Vec<Window>), ReadError> {
        let areas = self.core.screen_areas(self.diagnostics);
        self.core.wait_for_snapshot();
        let windows = self.core.windows_for_rescue(
            WindowFilterOptions::all_spaces_standard(),
            "standalone rescue window enumeration failed",
            self.diagnostics,
        )?;
        Ok((areas, windows))
    }

    pub(in crate::legacy::restore) fn rescue(&self) -> Result<RescueOutcome, ReadError> {
        let (areas, windows) = self.enumerate()?;
        let screens = &areas.screens;
        let candidates = windows
            .iter()
            .filter(|window| !is_slat_owned_window(window))
            .collect::<Vec<_>>();

        let mut readable = 0;
        let mut offscreen = 0;
        let mut moved = 0;

        for metadata in &candidates {
            let (snapshot, frame) = match self
                .core
                .fresh_live_window(legacy_surface_to_logical(metadata.id))
            {
                Ok(Some(live)) => {
                    let frame = live.frame;
                    (live, frame)
                }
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
            let Some(frame) = frame else {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    legacy_surface_to_logical(metadata.id),
                    "Accessibility returned no frame".into(),
                    snapshot.title.as_deref(),
                );
                continue;
            };
            readable += 1;
            if !is_offscreen(frame, screens) {
                continue;
            }
            let Some(live) = self.core.refresh_missing_accessibility_facts(
                legacy_surface_to_logical(metadata.id),
                snapshot,
            ) else {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    legacy_surface_to_logical(metadata.id),
                    "a direct read cannot find the window".into(),
                    None,
                );
                continue;
            };
            // The refresh only ever moves a window *out* of the candidate
            // set when it is now known to be on screen. A refresh that came
            // back without a frame, or without Accessibility facts (a direct
            // read that failed falls back to the snapshot's defaults), says
            // nothing new about the frame — the snapshot already showed it
            // offscreen — so the write is attempted and a real refusal is
            // counted, never a silent skip (ADR-0032). `is_worth_restoring`
            // makes the same distinction for `is_movable`.
            if let Some(refreshed_frame) = live.frame
                && !is_offscreen(refreshed_frame, screens)
            {
                continue;
            }
            if !is_worth_restoring(&live) {
                report_window_event(
                    self.diagnostics,
                    DiagnosticLevel::Info,
                    SKIPPED_MESSAGE,
                    legacy_surface_to_logical(metadata.id),
                    leave_alone_reason(&live),
                    live.title.as_deref(),
                );
                continue;
            }
            let (spaces, on_visible_space) = match self.core.space_scope(
                legacy_surface_to_logical(metadata.id),
                &areas.visible_spaces,
            ) {
                SpaceScope::Readable { spaces, visible } => (spaces, visible),
                SpaceScope::Unreadable(reason) => {
                    offscreen += 1;
                    if let Some(reason) = reason {
                        report_window_error(
                            self.diagnostics,
                            "window Space unreadable during rescue",
                            legacy_surface_to_logical(metadata.id),
                            reason,
                            live.title.as_deref(),
                        );
                    }
                    continue;
                }
            };

            offscreen += 1;
            report_rescued(self.diagnostics, legacy_surface_to_logical(metadata.id));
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
            candidates.len(),
            readable,
            offscreen,
            moved,
        ))
    }
}

/// The per-window `Notice` that a rescue wrote a window back on screen.
fn report_rescued(diagnostics: &dyn DiagnosticsReporting, window_id: LogicalWindowId) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Notice,
        "window rescued from offscreen",
        fields,
        BTreeMap::new(),
    ));
}
