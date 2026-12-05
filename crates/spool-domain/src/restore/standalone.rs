//! The engine-free rescue the standalone CLI runs: every standard window of
//! every Space is a candidate, Spool's own surfaces are not, and a window
//! whose application keeps it out of the way is left alone.

use super::core::{RestoreCore, SpaceScope, is_worth_restoring, leave_alone_reason};
use super::diagnostics::{report_window_error, report_window_event};
use super::geometry::{centered, is_offscreen};
use super::types::{RESCUE_SIZE, RescueOutcome};
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ReadError, Window, WindowFilterOptions,
    WindowId,
};
use std::collections::BTreeMap;

const SKIPPED_MESSAGE: &str =
    "standalone rescue skipped: the application keeps the window off screen";

/// `RestoreService::standalone_rescue` over the same ports. Kept in its own
/// module so the engine-backed rescue in `service.rs` stays readable.
pub(in crate::restore) struct StandaloneRescue<'a> {
    pub(in crate::restore) core: &'a RestoreCore<'a>,
    pub(in crate::restore) diagnostics: &'a dyn DiagnosticsReporting,
}

/// Whether a window belongs to Spool itself. The standalone rescue must not
/// move Spool's own stand-in surfaces back on screen.
pub(in crate::restore) fn is_spool_owned_window(window: &Window) -> bool {
    window.app_name.as_deref().is_some_and(|name| {
        let name = name.trim().to_ascii_lowercase();
        matches!(name.as_str(), "spool" | "spoolapp" | "spool app")
    })
}

impl StandaloneRescue<'_> {
    /// The port-level parts `RestoreService::standalone_rescue` is made of,
    /// so the service stays a thin constructor over them.
    pub(in crate::restore) fn enumerate(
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

    pub(in crate::restore) fn rescue(&self) -> Result<RescueOutcome, ReadError> {
        let (areas, windows) = self.enumerate()?;
        let screens = &areas.screens;
        let candidates = windows
            .iter()
            .filter(|window| !is_spool_owned_window(window))
            .collect::<Vec<_>>();

        let mut readable = 0;
        let mut offscreen = 0;
        let mut moved = 0;

        for metadata in &candidates {
            let (snapshot, frame) = match self.core.fresh_live_window(metadata.id) {
                Ok(Some(live)) => {
                    let frame = live.frame;
                    (live, frame)
                }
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
            let Some(frame) = frame else {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    metadata.id,
                    "Accessibility returned no frame".into(),
                    snapshot.title.as_deref(),
                );
                continue;
            };
            readable += 1;
            if !is_offscreen(frame, screens) {
                continue;
            }
            let Some(live) = self
                .core
                .refresh_missing_accessibility_facts(metadata.id, snapshot)
            else {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    metadata.id,
                    "a direct read cannot find the window".into(),
                    None,
                );
                continue;
            };
            let Some(frame) = live.frame else {
                continue;
            };
            if !is_offscreen(frame, screens) {
                continue;
            }
            // A direct read that failed hands back the snapshot's defaults
            // (`is_movable == false` and no other fact). Those defaults are
            // not the application keeping the window out of the way
            // (ADR-0032): the window is a failed read, diagnosed and counted
            // as such, never a deliberate skip.
            if !live.has_accessibility_facts() {
                report_window_error(
                    self.diagnostics,
                    "window frame unreadable during rescue",
                    metadata.id,
                    "a direct Accessibility read of the window failed".into(),
                    None,
                );
                continue;
            }
            if !is_worth_restoring(&live) {
                report_window_event(
                    self.diagnostics,
                    DiagnosticLevel::Info,
                    SKIPPED_MESSAGE,
                    metadata.id,
                    leave_alone_reason(&live),
                    live.title.as_deref(),
                );
                continue;
            }
            let (spaces, on_visible_space) =
                match self.core.space_scope(metadata.id, &areas.visible_spaces) {
                    SpaceScope::Readable { spaces, visible } => (spaces, visible),
                    SpaceScope::Unreadable(reason) => {
                        offscreen += 1;
                        if let Some(reason) = reason {
                            report_window_error(
                                self.diagnostics,
                                "window Space unreadable during rescue",
                                metadata.id,
                                reason,
                                live.title.as_deref(),
                            );
                        }
                        continue;
                    }
                };

            offscreen += 1;
            report_rescued(self.diagnostics, metadata.id);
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

        Ok(RescueOutcome::new(
            candidates.len(),
            readable,
            offscreen,
            moved,
        ))
    }
}

/// The per-window `Notice` that a rescue wrote a window back on screen.
fn report_rescued(diagnostics: &dyn DiagnosticsReporting, window_id: WindowId) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Notice,
        "window rescued from offscreen",
        fields,
        BTreeMap::new(),
    ));
}
