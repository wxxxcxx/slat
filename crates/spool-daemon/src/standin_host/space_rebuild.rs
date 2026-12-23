//! Pending rebuild draining, missing-visible-standin recovery, abandonment,
//! and `standin-space` diagnostic helpers inside `StandInHost`.

use super::host::StandInHost;
use super::space::{
    MAX_REBUILD_FAILURES, MAX_REBUILDS_PER_RECONCILE, MAX_TRANSIENT_SPACE_READ_FAILURES,
    PendingRebuild, SpaceReconcileOutcome, StandInMismatch, StandInSpaceRelocation,
};
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, KnownSpaces, LogicalWindowId, Rect, SnapshotTarget, SpaceId,
    StandInContent, StandInPresenter, WindowId,
};
use std::collections::{BTreeMap, BTreeSet};

impl StandInHost {
    /// Try a direct Space move first (ADR-0024 amendment).
    pub(crate) fn relocate_for_space_change(
        &mut self,
        window_id: LogicalWindowId,
        from_space: Option<SpaceId>,
        to_space: SpaceId,
        reason: &str,
        queue_rebuild_if_hidden: bool,
        retire_with_notice: bool,
    ) -> StandInSpaceRelocation {
        let was_presented = self.presented_rects.contains_key(&window_id);
        if was_presented && self.try_direct_space_move(window_id, from_space, to_space, reason) {
            return StandInSpaceRelocation::Moved;
        }
        if retire_with_notice {
            self.retire(window_id);
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(window_id));
            if let Some(from) = from_space {
                fields.insert("fromSpace".into(), from.0.to_string());
            }
            fields.insert("toSpace".into(), to_space.0.to_string());
            fields.insert("reason".into(), "window changed Space".into());
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "stand-in retired; window changed Space",
                fields,
            );
            return StandInSpaceRelocation::Retired;
        }
        if !was_presented {
            return StandInSpaceRelocation::NotPresented;
        }
        let content = self.standin_content_to_keep(window_id);
        self.retire(window_id);
        if queue_rebuild_if_hidden {
            self.queue_background_rebuild(window_id, to_space, content);
        }
        StandInSpaceRelocation::Retired
    }

    /// Retire a stand-in whose real window moved to another Space and report
    /// the bounded `Notice` when a cover was presented.
    pub(crate) fn retire_for_other_space(
        &mut self,
        window_id: LogicalWindowId,
        keep_space: SpaceId,
    ) {
        let was_presented = self.presented_rects.contains_key(&window_id);
        self.retire(window_id);
        if was_presented {
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(window_id));
            fields.insert("reason".into(), "window moved to another Space".into());
            fields.insert("space".into(), keep_space.0.to_string());
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "stand-in retired; window moved to another Space",
                fields,
            );
        }
    }

    pub(super) fn try_direct_space_move(
        &mut self,
        window_id: LogicalWindowId,
        from_space: Option<SpaceId>,
        to_space: SpaceId,
        reason: &str,
    ) -> bool {
        if !self.move_to_space(window_id, to_space) {
            return false;
        }
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), self.window_label(window_id));
        if let Some(from_space) = from_space {
            fields.insert("fromSpace".into(), from_space.0.to_string());
        }
        fields.insert("toSpace".into(), to_space.0.to_string());
        fields.insert("reason".into(), reason.into());
        self.report_standin_space(
            DiagnosticLevel::Notice,
            "stand-in moved to target Space",
            fields,
        );
        true
    }
    pub(super) fn rebuild_pending_standins(
        &mut self,
        spaces: &KnownSpaces,
        visible_spaces: &BTreeSet<SpaceId>,
        outcome: &mut SpaceReconcileOutcome,
    ) {
        let windows = self
            .space_reconciler
            .pending
            .keys()
            .copied()
            .collect::<Vec<_>>();
        let mut rebuilt = 0usize;
        for window_id in windows {
            let Some(mut entry) = self.space_reconciler.pending.get(&window_id).cloned() else {
                continue;
            };
            let target_visible = visible_spaces.contains(&entry.target_space);
            if target_visible != entry.target_visible {
                entry.target_visible = target_visible;
                entry.abandoned = false;
                entry.failures = 0;
                entry.rebuilds = 0;
            }
            if entry.abandoned || entry.awaiting_verification || !target_visible {
                self.space_reconciler.pending.insert(window_id, entry);
                continue;
            }
            if rebuilt >= MAX_REBUILDS_PER_RECONCILE {
                outcome.rebuild_budget_exhausted = true;
                self.space_reconciler.pending.insert(window_id, entry);
                continue;
            }
            match Self::cached_rebuild_projection(spaces, window_id, entry.target_space) {
                Some((rect, snapshot_target)) => {
                    if entry.presented {
                        self.retire(window_id);
                        entry.presented = false;
                    }
                    self.present_rebuild(
                        window_id,
                        rect,
                        entry.content.clone(),
                        snapshot_target,
                        outcome,
                    );
                    entry.presented = true;
                    rebuilt += 1;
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
                    self.space_reconciler.pending.insert(window_id, entry);
                }
                None => {
                    entry.rebuilds += 1;
                    entry.failures += 1;
                    if entry.failures >= MAX_REBUILD_FAILURES {
                        self.abandon_standin_rebuild(
                            spaces,
                            window_id,
                            &mut entry,
                            "no cached layout rect for the expected Space",
                            outcome,
                        );
                    }
                    self.space_reconciler.pending.insert(window_id, entry);
                }
            }
        }
    }

    pub(super) fn recover_missing_visible_standins(
        &mut self,
        spaces: &KnownSpaces,
        tiling: &BTreeSet<LogicalWindowId>,
        visible_spaces: &BTreeSet<SpaceId>,
        presented_ids: &BTreeSet<LogicalWindowId>,
    ) {
        for window_id in tiling {
            if presented_ids.contains(window_id)
                || self.space_reconciler.pending.contains_key(window_id)
            {
                continue;
            }
            let Some(space) = spaces.window_space(*window_id) else {
                continue;
            };
            if !visible_spaces.contains(&space) {
                continue;
            }
            let has_proxy = spaces
                .layout_memory_for_space(space)
                .is_some_and(|memory| memory.has_standin_proxy(*window_id));
            if !has_proxy {
                continue;
            }
            let content = self.standin_content_to_keep(*window_id);
            self.space_reconciler.pending.insert(
                *window_id,
                PendingRebuild {
                    target_space: space,
                    actual_spaces: Vec::new(),
                    standin_window: WindowId(0),
                    content,
                    awaiting_verification: false,
                    presented: false,
                    rebuilds: 0,
                    failures: 0,
                    abandoned: false,
                    target_visible: true,
                },
            );
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), self.window_label(*window_id));
            fields.insert("expectedSpace".into(), space.0.to_string());
            self.report_standin_space(
                DiagnosticLevel::Notice,
                "stand-in missing for snapshot proxy; rebuild queued in visible Space",
                fields,
            );
        }
    }

    pub(super) fn dismiss_misplaced_proxy(
        &mut self,
        window_id: LogicalWindowId,
        mismatch: StandInMismatch,
    ) {
        match mismatch {
            StandInMismatch::Space => self.retire(window_id),
            StandInMismatch::Rect => self.dismiss(window_id),
        }
    }

    pub(super) fn cached_rebuild_rect(
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        space: SpaceId,
    ) -> Option<Rect> {
        spaces
            .layout_memory_for_space(space)
            .and_then(|memory| memory.interaction_rect(window_id))
    }

    pub(super) fn cached_rebuild_projection(
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        space: SpaceId,
    ) -> Option<(Rect, Option<SnapshotTarget>)> {
        let memory = spaces.layout_memory_for_space(space)?;
        let rect = memory.interaction_rect(window_id)?;
        Some((rect, memory.projected_snapshot_target(window_id)))
    }

    pub(super) fn queue_background_rebuild(
        &mut self,
        window_id: LogicalWindowId,
        target_space: SpaceId,
        content: StandInContent,
    ) {
        self.space_reconciler
            .pending
            .entry(window_id)
            .or_insert(PendingRebuild {
                target_space,
                actual_spaces: Vec::new(),
                standin_window: WindowId(0),
                content,
                awaiting_verification: false,
                presented: false,
                rebuilds: 0,
                failures: 0,
                abandoned: false,
                target_visible: false,
            });
    }

    fn present_rebuild(
        &mut self,
        window_id: LogicalWindowId,
        rect: Rect,
        content: StandInContent,
        snapshot_target: Option<SnapshotTarget>,
        outcome: &mut SpaceReconcileOutcome,
    ) {
        self.present(window_id, rect, content);
        outcome.controls_to_refresh.push(window_id);
        if let Some(target) = snapshot_target {
            self.register_snapshot(window_id, target);
        }
    }

    pub(super) fn abandon_standin_rebuild(
        &mut self,
        spaces: &KnownSpaces,
        window_id: LogicalWindowId,
        entry: &mut PendingRebuild,
        reason: &str,
        outcome: &mut SpaceReconcileOutcome,
    ) {
        entry.abandoned = true;
        entry.awaiting_verification = false;
        self.snapshots.forget_screenshot(window_id);
        if let Some((rect, snapshot_target)) =
            Self::cached_rebuild_projection(spaces, window_id, entry.target_space)
        {
            self.present_rebuild(
                window_id,
                rect,
                StandInContent::Snapshot(None),
                snapshot_target,
                outcome,
            );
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

    pub(super) fn report_standin_space_read_failure(
        &mut self,
        window_id: LogicalWindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        reason: &str,
    ) {
        let failures = {
            let count = self
                .space_reconciler
                .space_read_failures
                .entry(window_id)
                .or_insert(0);
            *count += 1;
            *count
        };
        let message = if failures <= MAX_TRANSIENT_SPACE_READ_FAILURES {
            "stand-in Space membership unreadable; expected transient after present \
             (fail-closed, retried next reconcile)"
        } else if failures == MAX_TRANSIENT_SPACE_READ_FAILURES + 1 {
            "stand-in Space membership persistently unreadable"
        } else {
            return;
        };
        let level = if failures <= MAX_TRANSIENT_SPACE_READ_FAILURES {
            DiagnosticLevel::Notice
        } else {
            DiagnosticLevel::Error
        };
        let mut fields =
            self.standin_space_fields(window_id, expected_space, &[], standin_window, 0, false);
        fields.insert("reason".into(), reason.to_string());
        fields.insert("consecutiveFailures".into(), failures.to_string());
        self.report_standin_space(level, message, fields);
    }

    pub(super) fn report_standin_rect_exemption(&self, window_id: LogicalWindowId) {
        let mut fields = BTreeMap::new();
        fields.insert("windows".into(), self.window_label(window_id));
        fields.insert(
            "reason".into(),
            "the AppKit animation owns the animating cover's rect until landing".into(),
        );
        self.report_standin_space(
            DiagnosticLevel::Notice,
            "stand-in rect convergence exempted during a layout transition",
            fields,
        );
    }

    pub(super) fn standin_space_fields(
        &self,
        window_id: LogicalWindowId,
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
            ("window".into(), self.window_label(window_id)),
            ("expectedSpace".into(), expected_space.0.to_string()),
            ("actualSpaces".into(), actual),
            ("standinWindow".into(), standin_window.0.to_string()),
            ("rebuildCount".into(), rebuild_count.to_string()),
            ("abandoned".into(), abandoned.to_string()),
        ])
    }

    pub(super) fn report_standin_space(
        &self,
        level: DiagnosticLevel,
        message: &str,
        fields: BTreeMap<String, String>,
    ) {
        self.diagnostics.report(DiagnosticEvent::new(
            level,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
