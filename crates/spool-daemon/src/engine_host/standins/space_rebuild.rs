use super::space::{
    MAX_REBUILD_FAILURES, MAX_REBUILDS_PER_RECONCILE, MAX_TRANSIENT_SPACE_READ_FAILURES,
    PendingRebuild, StandInMismatch,
};
use super::*;
use spool_domain::{DiagnosticLevel, DirtyReason};
use spool_domain::{SnapshotTarget, StandInContent};

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(super) fn rebuild_pending_standins(&mut self, visible_spaces: &BTreeSet<SpaceId>) {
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
            match self.cached_rebuild_projection(window_id, entry.target_space) {
                Some((rect, snapshot_target)) => {
                    if entry.presented {
                        // The target Space rebuild must not reuse the
                        // proxy bound to the source Space (ADR-0024).
                        self.standins.retire(window_id);
                        entry.presented = false;
                    }
                    self.present_rebuild(window_id, rect, entry.content.clone(), snapshot_target);
                    entry.presented = true;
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

    /// Take a misplaced stand-in off screen before its rebuild.
    ///
    /// A wrong Space needs a new proxy: a resident window keeps the Space it
    /// was first ordered in on and cannot be re-bound (ADR-0024). A wrong rect
    /// stays in the same Space, so hiding keeps the resident window (and its
    /// picture) for the rebuild (Item #170).
    pub(super) fn dismiss_misplaced_proxy(
        &mut self,
        window_id: LogicalWindowId,
        mismatch: StandInMismatch,
    ) {
        match mismatch {
            StandInMismatch::Space => self.standins.retire(window_id),
            StandInMismatch::Rect => self.standins.dismiss(window_id),
        }
    }

    pub(super) fn cached_rebuild_rect(
        &self,
        window_id: LogicalWindowId,
        space: SpaceId,
    ) -> Option<Rect> {
        self.spaces
            .layout_memory_for_space(space)
            .and_then(|memory| memory.interaction_rect(window_id))
    }

    /// The rect and snapshot target a rebuild re-presents, read once from the
    /// same Layout Memory projection so the pair cannot come from two
    /// different remembered states. A `None` target means the remembered
    /// state is no longer a snapshot proxy.
    pub(super) fn cached_rebuild_projection(
        &self,
        window_id: LogicalWindowId,
        space: SpaceId,
    ) -> Option<(Rect, Option<SnapshotTarget>)> {
        let memory = self.spaces.layout_memory_for_space(space)?;
        let rect = memory.interaction_rect(window_id)?;
        Some((rect, memory.projected_snapshot_target(window_id)))
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn pending_rebuild_target(
        &self,
        window_id: LogicalWindowId,
    ) -> Option<SpaceId> {
        self.standin_space
            .pending
            .get(&window_id)
            .map(|entry| entry.target_space)
    }

    /// Queue a pending rebuild for a background snapshot proxy whose
    /// zero-flash `present_on_space` failed; the real window stays untouched
    /// until the Space becomes visible and the normal rebuild handles it.
    pub(in crate::engine_host) fn queue_background_standin_rebuild(
        &mut self,
        window_id: LogicalWindowId,
        target_space: SpaceId,
        content: StandInContent,
    ) {
        self.standin_space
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

    /// The content a frame rewrite or rebuild keeps: the last screenshot if
    /// one arrived, otherwise the snapshot-less placeholder (ADR-0025).
    pub(super) fn standin_content_to_keep(&self, window_id: LogicalWindowId) -> StandInContent {
        self.standins
            .standin_content(window_id)
            .unwrap_or(StandInContent::Snapshot(None))
    }

    /// Present the cover a rebuild created and wire the capture chain to it.
    ///
    /// The rect and the target come from one Layout Memory projection, so the
    /// worker captures a frame with the stand-in's proportions. Reusing the
    /// target captured when the stand-in was dismissed would keep the old
    /// capture size and stretch the image over the new rect (ADR-0032
    /// constraint 1). No target means the remembered state is not a proxy any
    /// more: register nothing and let the next layout pass apply its own
    /// projection.
    pub(super) fn present_rebuild(
        &mut self,
        window_id: LogicalWindowId,
        rect: Rect,
        content: StandInContent,
        snapshot_target: Option<SnapshotTarget>,
    ) {
        self.standins.present(window_id, rect, content);
        // The rebuild creates a new platform window, which starts with no
        // control presentation. Re-push the cluster from the capability state
        // the engine already holds so a pointer that never moved still sees a
        // live cluster.
        self.present_standin_controls(window_id);
        if let Some(target) = snapshot_target {
            self.standins.register_snapshot(window_id, target);
        }
    }

    pub(super) fn abandon_standin_rebuild(
        &mut self,
        window_id: LogicalWindowId,
        entry: &mut PendingRebuild,
        reason: &str,
    ) {
        entry.abandoned = true;
        entry.awaiting_verification = false;
        // Keep a visible container: one snapshot-less placeholder, badge
        // included (ADR-0025).
        //
        // The abandoned stand-in keeps its snapshot worker (Item #170 P1):
        // presenting without registering left a fresh platform window with no
        // capture chain at all, so it stayed blank glass for the rest of its
        // life. The target comes from the same Layout Memory projection as the
        // rect, so the worker captures a frame with the stand-in's proportions.
        if let Some((rect, snapshot_target)) =
            self.cached_rebuild_projection(window_id, entry.target_space)
        {
            self.present_rebuild(
                window_id,
                rect,
                StandInContent::Snapshot(None),
                snapshot_target,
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

    /// A presented stand-in whose Space membership could not be read.
    ///
    /// The read is fail-closed: nothing is dismissed, rewritten, or rebuilt on
    /// an unreadable fact, so the stand-in stays untouched until a readable
    /// membership arrives. A stand-in presented in this generation may not be
    /// listed by the platform yet, so the first few generations are `Notice`
    /// and the wording says the transient is expected. Crossing the bound means
    /// the read keeps failing for a real reason: one `Error` is written for the
    /// episode, and later failures stay silent until a read succeeds and resets
    /// the count.
    pub(super) fn report_standin_space_read_failure(
        &mut self,
        window_id: LogicalWindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        reason: &str,
    ) {
        let failures = {
            let count = self
                .standin_space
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
            // This episode already escalated; do not repeat the Error.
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

    /// One Notice per animation episode for a cover whose rect convergence was
    /// skipped. The exemption is deliberate (the AppKit animation owns the
    /// rect), so it must be filterable by message and window, in the same
    /// shape as the transition and drag suppression diagnostics.
    pub(super) fn report_standin_rect_exemption(&self, window_id: LogicalWindowId) {
        let mut fields = BTreeMap::new();
        fields.insert("windows".into(), self.window_label(window_id).to_string());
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
            ("window".into(), self.window_label(window_id).to_string()),
            ("expectedSpace".into(), expected_space.0.to_string()),
            ("actualSpaces".into(), actual),
            ("standinWindow".into(), standin_window.0.to_string()),
            ("rebuildCount".into(), rebuild_count.to_string()),
            ("abandoned".into(), abandoned.to_string()),
        ])
    }

    pub(in crate::engine_host) fn report_standin_space(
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
