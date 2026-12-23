//! Stand-In Space Reconcile and Space-change relocation inside `StandInHost`.
//!
//! Stand-ins try a direct Space move first and fall back to retire/rebuild
//! once the target Space is visible (ADR-0024 amendment).

use super::host::{StandInHost, platform_window_number};
use spool_domain::{
    DiagnosticLevel, KnownSpaces, LogicalWindowId, SpaceId, StandInContent, StandInPresenter,
    WindowId, rectangles_within_tolerance,
};
use std::collections::{BTreeMap, BTreeSet};

/// How many stand-ins one reconcile may re-present. The rest stay pending and
/// ask the caller to mark `DirtyReason::StandinRebuildPending`.
pub(super) const MAX_REBUILDS_PER_RECONCILE: usize = 2;
/// Consecutive failed rebuilds before this window is abandoned for the round.
pub(super) const MAX_REBUILD_FAILURES: u32 = 3;
/// Unreadable Space reads allowed as post-present transient before `Error`.
pub(super) const MAX_TRANSIENT_SPACE_READ_FAILURES: u32 = 3;

#[derive(Debug, Clone)]
pub(super) struct PendingRebuild {
    pub(super) target_space: SpaceId,
    pub(super) actual_spaces: Vec<SpaceId>,
    pub(super) standin_window: WindowId,
    pub(super) content: StandInContent,
    pub(super) awaiting_verification: bool,
    pub(super) presented: bool,
    pub(super) rebuilds: u32,
    pub(super) failures: u32,
    pub(super) abandoned: bool,
    pub(super) target_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StandInMismatch {
    Space,
    Rect,
}

impl StandInMismatch {
    fn messages(self) -> (&'static str, &'static str) {
        match self {
            Self::Space => (
                "stand-in Space mismatch detected",
                "stand-in Space mismatch dismissed the stand-in",
            ),
            Self::Rect => (
                "stand-in rect mismatch detected",
                "stand-in rect mismatch dismissed the stand-in",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RectObservation {
    Consistent,
    Unreadable,
    Rewritten,
    Dismissed,
}

impl RectObservation {
    fn verifies_pending_rebuild(self) -> bool {
        matches!(self, Self::Consistent | Self::Unreadable)
    }
}

/// Presentation-layer state for misplaced stand-ins. Never persisted.
#[derive(Debug, Default)]
pub(super) struct StandInSpaceReconciler {
    pub(super) pending: BTreeMap<LogicalWindowId, PendingRebuild>,
    pub(super) rect_deviations: BTreeMap<LogicalWindowId, u32>,
    pub(super) space_read_failures: BTreeMap<LogicalWindowId, u32>,
    pub(super) rect_exemptions_reported: BTreeSet<LogicalWindowId>,
}

impl StandInSpaceReconciler {
    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.rect_deviations.clear();
        self.space_read_failures.clear();
        self.rect_exemptions_reported.clear();
    }
}

/// Structured side-effects returned to `EngineHost` after Stand-In Space Reconcile.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[must_use]
pub(crate) struct SpaceReconcileOutcome {
    /// Windows whose stand-in was rewritten or rebuilt and need their control
    /// cluster re-pushed by `EngineHost`.
    pub(crate) controls_to_refresh: Vec<LogicalWindowId>,
    /// Per-reconcile rebuild budget was exhausted; caller must mark
    /// `DirtyReason::StandinRebuildPending`.
    pub(crate) rebuild_budget_exhausted: bool,
}

/// Outcome of attempting to relocate a stand-in when its real window changed Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StandInSpaceRelocation {
    NotPresented,
    Moved,
    Retired,
}

impl StandInHost {
    /// Runs at the end of a reconcile that consumed a Dirty Mark. Only
    /// presented stand-ins are inspected; a consistent desktop produces no log.
    pub(crate) fn reconcile_spaces(
        &mut self,
        spaces: &KnownSpaces,
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<LogicalWindowId>,
    ) -> SpaceReconcileOutcome {
        let mut outcome = SpaceReconcileOutcome::default();
        let tiling = spaces
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();

        self.space_reconciler.pending.retain(|window_id, entry| {
            let logical = *window_id;
            let Some(space) = spaces.window_space(logical) else {
                return false;
            };
            entry.target_space = space;
            tiling.contains(&logical)
                && spaces
                    .layout_memory_for_space(space)
                    .is_some_and(|memory| memory.has_standin_proxy(logical))
        });

        let presented: Vec<(LogicalWindowId, WindowId)> = self
            .presented_rects
            .keys()
            .filter_map(|logical| {
                self.presenter
                    .stand_in_window_number(*logical)
                    .and_then(platform_window_number)
                    .map(|number| (*logical, number))
            })
            .collect();
        for (window_id, standin_window) in &presented {
            self.check_standin_space(
                spaces,
                *window_id,
                *standin_window,
                visible_spaces,
                animated,
                &mut outcome,
            );
        }

        let presented_ids: BTreeSet<LogicalWindowId> =
            presented.iter().map(|(window_id, _)| *window_id).collect();
        self.space_reconciler
            .rect_deviations
            .retain(|window_id, _| {
                !animated.contains(window_id) && presented_ids.contains(window_id)
            });
        self.space_reconciler
            .rect_exemptions_reported
            .retain(|window_id| presented_ids.contains(window_id) && animated.contains(window_id));
        self.space_reconciler
            .space_read_failures
            .retain(|window_id, _| presented_ids.contains(window_id));

        self.recover_missing_visible_standins(spaces, &tiling, visible_spaces, &presented_ids);
        self.rebuild_pending_standins(spaces, visible_spaces, &mut outcome);
        outcome
    }

    fn check_standin_space(
        &mut self,
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        standin_window: WindowId,
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<LogicalWindowId>,
        outcome: &mut SpaceReconcileOutcome,
    ) {
        let Some(expected_space) = spaces.window_space(window_id) else {
            return;
        };
        let actual_spaces = match self.display_reading.spaces_of_window(standin_window) {
            Ok(Some(spaces)) if !spaces.is_empty() => {
                self.space_reconciler.space_read_failures.remove(&window_id);
                spaces
            }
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
            if self
                .space_reconciler
                .pending
                .get(&window_id)
                .is_some_and(|entry| entry.abandoned)
            {
                return;
            }
            let observation = self.check_standin_rect(
                spaces,
                window_id,
                standin_window,
                expected_space,
                &actual_spaces,
                visible_spaces,
                animated,
                outcome,
            );
            if observation.verifies_pending_rebuild() {
                self.space_reconciler.pending.remove(&window_id);
            }
            return;
        }
        if self
            .space_reconciler
            .pending
            .get(&window_id)
            .is_some_and(|entry| entry.abandoned)
        {
            return;
        }
        self.dismiss_misplaced_standin(
            spaces,
            window_id,
            standin_window,
            expected_space,
            actual_spaces,
            visible_spaces.contains(&expected_space),
            StandInMismatch::Space,
            outcome,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn check_standin_rect(
        &mut self,
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        actual_spaces: &[SpaceId],
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<LogicalWindowId>,
        outcome: &mut SpaceReconcileOutcome,
    ) -> RectObservation {
        if animated.contains(&window_id) {
            if self
                .space_reconciler
                .rect_exemptions_reported
                .insert(window_id)
            {
                self.report_standin_rect_exemption(window_id);
            }
            return RectObservation::Unreadable;
        }
        let Some(expected_rect) = Self::cached_rebuild_rect(spaces, window_id, expected_space)
        else {
            return RectObservation::Unreadable;
        };
        let Some(actual_rect) = self.presenter.stand_in_window_frame(window_id) else {
            return RectObservation::Unreadable;
        };
        if rectangles_within_tolerance(expected_rect, actual_rect) {
            self.space_reconciler.rect_deviations.remove(&window_id);
            return RectObservation::Consistent;
        }

        let deviations = {
            let count = self
                .space_reconciler
                .rect_deviations
                .entry(window_id)
                .or_insert(0);
            *count += 1;
            *count
        };
        if deviations == 1 {
            let content = self.standin_content_to_keep(window_id);
            self.present(window_id, expected_rect, content);
            outcome.controls_to_refresh.push(window_id);
            let rebuilds = self
                .space_reconciler
                .pending
                .get(&window_id)
                .map_or(0, |entry| entry.rebuilds);
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "stand-in rect mismatch rewrote the stand-in frame",
                self.standin_space_fields(
                    window_id,
                    expected_space,
                    actual_spaces,
                    standin_window,
                    rebuilds,
                    false,
                ),
            );
            return RectObservation::Rewritten;
        }

        self.dismiss_misplaced_standin(
            spaces,
            window_id,
            standin_window,
            expected_space,
            actual_spaces.to_vec(),
            visible_spaces.contains(&expected_space),
            StandInMismatch::Rect,
            outcome,
        );
        RectObservation::Dismissed
    }

    #[allow(clippy::too_many_arguments)]
    fn dismiss_misplaced_standin(
        &mut self,
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        actual_spaces: Vec<SpaceId>,
        target_visible: bool,
        mismatch: StandInMismatch,
        outcome: &mut SpaceReconcileOutcome,
    ) {
        if mismatch == StandInMismatch::Space
            && self.try_direct_space_move(
                window_id,
                None,
                expected_space,
                "misplaced stand-in moved",
            )
        {
            self.space_reconciler.pending.remove(&window_id);
            self.space_reconciler.rect_deviations.remove(&window_id);
            self.space_reconciler.space_read_failures.remove(&window_id);
            return;
        }
        let (failures, rebuilds) =
            self.space_reconciler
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
        let content = self.standin_content_to_keep(window_id);
        self.dismiss_misplaced_proxy(window_id, mismatch);
        self.space_reconciler.rect_deviations.remove(&window_id);
        self.space_reconciler.space_read_failures.remove(&window_id);

        let (detected_message, dismissed_message) = mismatch.messages();
        self.report_standin_space(
            DiagnosticLevel::Notice,
            detected_message,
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
            dismissed_message,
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
            awaiting_verification: false,
            presented: false,
            rebuilds,
            failures,
            abandoned: false,
            target_visible,
        };
        if failures >= MAX_REBUILD_FAILURES {
            let reason = match mismatch {
                StandInMismatch::Space => {
                    "three consecutive rebuilds stayed outside the expected Space"
                }
                StandInMismatch::Rect => {
                    "three consecutive rebuilds stayed outside the expected frame"
                }
            };
            self.abandon_standin_rebuild(spaces, window_id, &mut entry, reason, outcome);
        }
        self.space_reconciler.pending.insert(window_id, entry);
    }
}
