//! Space reconciliation for Spool-owned stand-in windows.
//!
//! A stand-in's Space is decided by the Space that is frontmost when its
//! platform window first orders on screen, so a `present` issued while the
//! target Space is not frontmost leaves the proxy on the wrong Space. The
//! platform has no binding interface, so the only convergence path is to
//! dismiss the misplaced proxy and present it again once the target Space is
//! visible (ADR-0024). This module owns that presentation-layer state.

use super::EngineHost;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DirtyReason, DisplayInfo, Rect, SnapshotTarget, SpaceId,
    StandInContent, WindowId, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};

/// How many stand-ins one reconcile may re-present. The rest stay pending and
/// mark the scheduler dirty so the next reconcile continues the work.
const MAX_REBUILDS_PER_RECONCILE: usize = 2;
/// Consecutive failed rebuilds before this window is abandoned for the round.
const MAX_REBUILD_FAILURES: u32 = 3;

#[derive(Debug, Clone)]
struct PendingRebuild {
    target_space: SpaceId,
    /// Space membership that made the stand-in misplaced, kept so every
    /// diagnostic for this window can report it.
    actual_spaces: Vec<SpaceId>,
    /// The platform window number last observed for this stand-in.
    standin_window: WindowId,
    content: StandInContent,
    snapshot_target: Option<SnapshotTarget>,
    /// Re-presented and awaiting the next Space read: consistent clears the
    /// entry, still misplaced counts as one failed rebuild.
    awaiting_verification: bool,
    /// Whether this entry's stand-in window is currently on screen. Detection
    /// normally dismisses before the rebuild phase runs; this flag keeps the
    /// rebuild from re-presenting an existing platform window (which would
    /// only order it front instead of rebinding its Space).
    presented: bool,
    /// Rebuild attempts made so far, reported as `rebuildCount`.
    rebuilds: u32,
    /// Consecutive failed rebuilds; reaching three abandons the round.
    failures: u32,
    abandoned: bool,
    /// Last observed visibility of `target_space`; one flip clears the
    /// abandonment flag and allows a new round.
    target_visible: bool,
}

/// Presentation-layer state for misplaced stand-ins. Never persisted.
#[derive(Debug, Default)]
pub(crate) struct StandInSpaceReconciler {
    pending: BTreeMap<WindowId, PendingRebuild>,
}

impl StandInSpaceReconciler {
    fn clear(&mut self) {
        self.pending.clear();
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: spool_domain::DiagnosticsReporting,
{
    /// `dismiss_all` and `stop` drop the rebuild table: it is a one-shot
    /// intent, not layout truth.
    pub(crate) fn clear_standin_space_rebuilds(&mut self) {
        self.standin_space.clear();
    }

    /// Runs at the end of a reconcile that consumed a Dirty Mark. Only
    /// presented stand-ins are inspected, and a consistent one produces no
    /// log so an idle desktop stays quiet.
    pub(super) fn reconcile_standin_spaces(&mut self, visible: &[(SpaceId, DisplayInfo)]) {
        let visible_spaces = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        let tiling = self
            .engine
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();

        // A pending entry only makes sense while the window still tiles as a
        // snapshot proxy: a window that became Normal/Centered in the layout
        // memory no longer needs (and must not get) a stand-in.
        self.standin_space.pending.retain(|window_id, entry| {
            let Some(space) = self.engine.window_space(*window_id) else {
                return false;
            };
            // A window moved to another Known Space while pending must rebuild
            // in its current Space, not the one it was misplaced in.
            entry.target_space = space;
            tiling.contains(window_id)
                && self
                    .engine
                    .layout_memory_for_space(space)
                    .is_some_and(|memory| memory.has_standin_proxy(*window_id))
        });

        for (window_id, standin_window) in self.standins.presented_standins() {
            self.check_standin_space(window_id, standin_window, &visible_spaces);
        }

        // Entries whose window left the tiling set were pruned above, so
        // every rebuild attempted here is still for a tiled window.
        self.rebuild_pending_standins(&visible_spaces);
    }

    fn check_standin_space(
        &mut self,
        window_id: WindowId,
        standin_window: WindowId,
        visible_spaces: &BTreeSet<SpaceId>,
    ) {
        let Some(expected_space) = self.engine.window_space(window_id) else {
            // No Known Space owns the real window any more: the existing
            // retain/vanish paths decide what happens to the stand-in.
            return;
        };
        let actual_spaces = match self.desktop.spaces_of_window(standin_window) {
            Ok(Some(spaces)) if !spaces.is_empty() => spaces,
            Ok(_) => {
                self.report_standin_space_read_failure(
                    window_id,
                    standin_window,
                    expected_space,
                    "the desktop read returned no Space",
                );
                return;
            }
            Err(error) => {
                self.report_standin_space_read_failure(
                    window_id,
                    standin_window,
                    expected_space,
                    &error.to_string(),
                );
                return;
            }
        };
        if actual_spaces.contains(&expected_space) {
            // The stand-in sits where the engine says its window belongs.
            self.standin_space.pending.remove(&window_id);
            return;
        }
        if self
            .standin_space
            .pending
            .get(&window_id)
            .is_some_and(|entry| entry.abandoned)
        {
            // An abandoned placeholder that is itself misplaced stays put
            // until the target Space's visibility flips.
            return;
        }
        self.dismiss_misplaced_standin(
            window_id,
            standin_window,
            expected_space,
            actual_spaces,
            visible_spaces.contains(&expected_space),
        );
    }

    fn dismiss_misplaced_standin(
        &mut self,
        window_id: WindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        actual_spaces: Vec<SpaceId>,
        target_visible: bool,
    ) {
        let (failures, rebuilds) =
            self.standin_space
                .pending
                .get(&window_id)
                .map_or((0, 0), |entry| {
                    (
                        if entry.awaiting_verification {
                            entry.failures + 1
                        } else {
                            entry.failures
                        },
                        entry.rebuilds,
                    )
                });
        // Capture before dismiss: dismissing clears the screenshot cache and
        // the snapshot registration this rebuild needs.
        let content = self
            .standins
            .standin_content(window_id)
            .unwrap_or(StandInContent::Snapshot(None));
        let snapshot_target = self.standins.standin_snapshot_target(window_id);
        self.standins.dismiss(window_id);

        self.report_standin_space(
            DiagnosticLevel::Notice,
            "stand-in Space mismatch detected",
            self.standin_space_fields(
                window_id,
                expected_space,
                &actual_spaces,
                standin_window,
                rebuilds,
                false,
            ),
        );
        self.report_standin_space(
            DiagnosticLevel::Notice,
            "stand-in Space mismatch dismissed the stand-in",
            self.standin_space_fields(
                window_id,
                expected_space,
                &actual_spaces,
                standin_window,
                rebuilds,
                false,
            ),
        );

        let mut entry = PendingRebuild {
            target_space: expected_space,
            actual_spaces,
            standin_window,
            content,
            snapshot_target,
            awaiting_verification: false,
            presented: false,
            rebuilds,
            failures,
            abandoned: false,
            target_visible,
        };
        if failures >= MAX_REBUILD_FAILURES {
            self.abandon_standin_rebuild(
                window_id,
                &mut entry,
                "three consecutive rebuilds stayed outside the expected Space",
            );
        }
        self.standin_space.pending.insert(window_id, entry);
    }

    fn rebuild_pending_standins(&mut self, visible_spaces: &BTreeSet<SpaceId>) {
        let windows = self
            .standin_space
            .pending
            .keys()
            .copied()
            .collect::<Vec<_>>();
        let mut rebuilt = 0usize;
        let mut budget_exhausted = false;
        for window_id in windows {
            let Some(mut entry) = self.standin_space.pending.get(&window_id).cloned() else {
                continue;
            };
            let target_visible = visible_spaces.contains(&entry.target_space);
            if target_visible != entry.target_visible {
                // One visibility flip clears abandonment and allows a new
                // round, as ADR-0024 requires.
                entry.target_visible = target_visible;
                entry.abandoned = false;
                entry.failures = 0;
                entry.rebuilds = 0;
            }
            if entry.abandoned || entry.awaiting_verification || !target_visible {
                self.standin_space.pending.insert(window_id, entry);
                continue;
            }
            if rebuilt >= MAX_REBUILDS_PER_RECONCILE {
                budget_exhausted = true;
                self.standin_space.pending.insert(window_id, entry);
                continue;
            }
            match self.cached_rebuild_rect(window_id, entry.target_space) {
                Some(rect) => {
                    if entry.presented {
                        self.standins.dismiss(window_id);
                        entry.presented = false;
                    }
                    self.standins
                        .present(window_id, rect, entry.content.clone());
                    entry.presented = true;
                    if let Some(target) = entry.snapshot_target {
                        self.standins.register_snapshot(window_id, target);
                    }
                    rebuilt += 1;
                    // The next Space read verifies this attempt: consistent
                    // clears the entry, misplaced counts one failed rebuild.
                    entry.rebuilds += 1;
                    entry.awaiting_verification = true;
                    self.report_standin_space(
                        DiagnosticLevel::Notice,
                        "stand-in Space stand-in rebuilt",
                        self.standin_space_fields(
                            window_id,
                            entry.target_space,
                            &entry.actual_spaces,
                            entry.standin_window,
                            entry.rebuilds,
                            false,
                        ),
                    );
                    self.standin_space.pending.insert(window_id, entry);
                }
                None => {
                    // No cached rect: never read the real window's live frame.
                    entry.rebuilds += 1;
                    entry.failures += 1;
                    if entry.failures >= MAX_REBUILD_FAILURES {
                        self.abandon_standin_rebuild(
                            window_id,
                            &mut entry,
                            "no cached layout rect for the expected Space",
                        );
                    }
                    self.standin_space.pending.insert(window_id, entry);
                }
            }
        }
        if budget_exhausted {
            self.scheduler
                .mark_dirty(DirtyReason::StandinRebuildPending);
        }
    }

    fn cached_rebuild_rect(&self, window_id: WindowId, space: SpaceId) -> Option<Rect> {
        self.engine
            .layout_memory_for_space(space)
            .and_then(|memory| memory.interaction_rect(window_id))
    }

    fn abandon_standin_rebuild(
        &mut self,
        window_id: WindowId,
        entry: &mut PendingRebuild,
        reason: &str,
    ) {
        entry.abandoned = true;
        entry.awaiting_verification = false;
        // Keep a visible container: one snapshot-less placeholder, badge
        // included (ADR-0025).
        if let Some(rect) = self.cached_rebuild_rect(window_id, entry.target_space) {
            self.standins
                .present(window_id, rect, StandInContent::Snapshot(None));
            entry.presented = true;
        }
        let mut fields = self.standin_space_fields(
            window_id,
            entry.target_space,
            &entry.actual_spaces,
            entry.standin_window,
            entry.rebuilds,
            true,
        );
        fields.insert("reason".into(), reason.to_string());
        self.report_standin_space(
            DiagnosticLevel::Error,
            "stand-in Space rebuild abandoned",
            fields,
        );
    }

    fn report_standin_space_read_failure(
        &self,
        window_id: WindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        reason: &str,
    ) {
        let mut fields =
            self.standin_space_fields(window_id, expected_space, &[], standin_window, 0, false);
        fields.insert("reason".into(), reason.to_string());
        self.report_standin_space(
            DiagnosticLevel::Info,
            "stand-in Space membership unreadable",
            fields,
        );
    }

    fn standin_space_fields(
        &self,
        window_id: WindowId,
        expected_space: SpaceId,
        actual_spaces: &[SpaceId],
        standin_window: WindowId,
        rebuild_count: u32,
        abandoned: bool,
    ) -> BTreeMap<String, String> {
        let actual = actual_spaces
            .iter()
            .map(|space| space.0.to_string())
            .collect::<Vec<_>>()
            .join(",");
        BTreeMap::from([
            ("window".into(), window_id.0.to_string()),
            ("expectedSpace".into(), expected_space.0.to_string()),
            ("actualSpaces".into(), actual),
            ("standinWindow".into(), standin_window.0.to_string()),
            ("rebuildCount".into(), rebuild_count.to_string()),
            ("abandoned".into(), abandoned.to_string()),
        ])
    }

    fn report_standin_space(
        &self,
        level: DiagnosticLevel,
        message: &str,
        fields: BTreeMap<String, String>,
    ) {
        self.standin_diagnostics.report(DiagnosticEvent::new(
            level,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
