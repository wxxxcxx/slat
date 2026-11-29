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
    StandInContent, WindowId, WindowWriting, rectangles_within_tolerance,
};
use std::collections::{BTreeMap, BTreeSet};

/// How many stand-ins one reconcile may re-present. The rest stay pending and
/// mark the scheduler dirty so the next reconcile continues the work.
const MAX_REBUILDS_PER_RECONCILE: usize = 2;
/// Consecutive failed rebuilds before this window is abandoned for the round.
const MAX_REBUILD_FAILURES: u32 = 3;
/// Reconciles a presented stand-in's Space membership may stay unreadable
/// before the state stops being the expected post-present transient. A newly
/// presented Spool-owned window may not be listed on the first read; past this
/// bound the read is failing for a real reason and is reported as an `Error`.
const MAX_TRANSIENT_SPACE_READ_FAILURES: u32 = 3;

#[derive(Debug, Clone)]
struct PendingRebuild {
    target_space: SpaceId,
    /// Space membership that made the stand-in misplaced, kept so every
    /// diagnostic for this window can report it.
    actual_spaces: Vec<SpaceId>,
    /// The platform window number last observed for this stand-in.
    standin_window: WindowId,
    content: StandInContent,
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

/// Which invariant made a stand-in inconsistent with the engine's facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StandInMismatch {
    /// The Spool-owned window sits on a Space the engine does not expect.
    Space,
    /// The Spool-owned window's frame drifted from the cached layout rect.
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

/// What one rect comparison concluded for a presented stand-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RectObservation {
    /// Inside the tolerance: the rebuild, if any, is verified.
    Consistent,
    /// Spool has no cached rect or no Spool-owned frame to compare: no fact,
    /// no action.
    Unreadable,
    /// First tier: the frame was rewritten once and the stand-in stayed up.
    Rewritten,
    /// Second tier: the stand-in was dismissed and marked for rebuild.
    Dismissed,
}

impl RectObservation {
    /// Only a stand-in whose rect is verified (or cannot be observed) clears
    /// its pending rebuild. A rewrite keeps the entry so a later dismissal is
    /// counted as a failed rebuild, and a dismissal installs a new entry.
    fn verifies_pending_rebuild(self) -> bool {
        matches!(self, Self::Consistent | Self::Unreadable)
    }
}

/// Presentation-layer state for misplaced stand-ins. Never persisted.
#[derive(Debug, Default)]
pub(crate) struct StandInSpaceReconciler {
    pending: BTreeMap<WindowId, PendingRebuild>,
    /// Consecutive rect mismatches per presented stand-in. This is a separate
    /// counter from `PendingRebuild::rebuilds`: the first observation rewrites
    /// the frame, the second escalates to destroy-and-rebuild, and a frame
    /// back inside the tolerance clears it. Dismissing the stand-in ends the
    /// observation target, so the rebuilt platform window starts at zero.
    /// The 3-strike rebuild failure counter still bounds a window that stays
    /// clamped after every rebuild.
    rect_deviations: BTreeMap<WindowId, u32>,
    /// Consecutive reconciles that could not read a presented stand-in's Space,
    /// keyed by the real window. The first read after a present regularly
    /// misses because the platform has not listed the Spool-owned window yet,
    /// so a few generations are expected and only bound the escalation; a
    /// readable membership resets the count.
    space_read_failures: BTreeMap<WindowId, u32>,
    /// Animating covers whose rect-convergence exemption has already been
    /// announced this animation episode. The exemption repeats on every
    /// reconcile until the landing, but the diagnostic must not: one Notice per
    /// window per episode, matching the "no per-tick diagnostic flood" rule the
    /// drag and transition diagnostics follow. Entries are pruned once the
    /// window is no longer animated, so a later transition announces again.
    rect_exemptions_reported: BTreeSet<WindowId>,
}

impl StandInSpaceReconciler {
    fn clear(&mut self) {
        self.pending.clear();
        self.rect_deviations.clear();
        self.space_read_failures.clear();
        self.rect_exemptions_reported.clear();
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

        // The transition timeline owns the *rect* of every window it animates:
        // it presents the animated frame each tick while Layout Memory stays
        // frozen at the pre-transition frame until the landing records the
        // target. Rect convergence would compare the moving cover against that
        // deliberately stale rect and present the cover back at its starting
        // frame, so an animating cover is not a rect-convergence target. Space
        // membership is still reconciled — a cover on the wrong Space is a real
        // defect and keeps walking the existing destroy-and-rebuild path
        // (ticket 06). The first reconcile after landing re-evaluates the rect,
        // which is correct again by then. Without an animation this set is
        // empty, so the instant path keeps converging exactly as before.
        let animated = self.presentation.animated_windows();
        let presented = self.standins.presented_standins();
        for (window_id, standin_window) in &presented {
            self.check_standin_space(*window_id, *standin_window, &visible_spaces, &animated);
        }
        // A stand-in that is gone has no frame to converge; forget its count so
        // a later presentation starts a new observation. An animating cover's
        // count is dropped too: its divergence is the animation delta, not a
        // drift episode, and convergence after landing starts from zero.
        self.standin_space.rect_deviations.retain(|window_id, _| {
            !animated.contains(window_id)
                && presented
                    .iter()
                    .any(|(presented_id, _)| presented_id == window_id)
        });
        // The exemption Notice is episode-scoped too: keep the mark only while
        // the window still animates and is presented, so the next transition
        // announces its own exemption instead of inheriting this one.
        self.standin_space
            .rect_exemptions_reported
            .retain(|window_id| {
                animated.contains(window_id)
                    && presented
                        .iter()
                        .any(|(presented_id, _)| presented_id == window_id)
            });
        // Same rule for the Space-read episode: a window whose stand-in is no
        // longer presented starts from zero when one is presented again.
        self.standin_space
            .space_read_failures
            .retain(|window_id, _| {
                presented
                    .iter()
                    .any(|(presented_id, _)| presented_id == window_id)
            });

        // Entries whose window left the tiling set were pruned above, so
        // every rebuild attempted here is still for a tiled window.
        self.rebuild_pending_standins(&visible_spaces);
    }

    fn check_standin_space(
        &mut self,
        window_id: WindowId,
        standin_window: WindowId,
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<WindowId>,
    ) {
        let Some(expected_space) = self.engine.window_space(window_id) else {
            // No Known Space owns the real window any more: the existing
            // retain/vanish paths decide what happens to the stand-in.
            return;
        };
        let actual_spaces = match self.desktop.spaces_of_window(standin_window) {
            Ok(Some(spaces)) if !spaces.is_empty() => {
                // A readable membership ends any transient read-failure
                // episode for this window.
                self.standin_space.space_read_failures.remove(&window_id);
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
            // The stand-in sits where the engine says its window belongs.
            if self
                .standin_space
                .pending
                .get(&window_id)
                .is_some_and(|entry| entry.abandoned)
            {
                // An abandoned placeholder stays untouched, rect included,
                // until the target Space's visibility flips.
                return;
            }
            let observation = self.check_standin_rect(
                window_id,
                standin_window,
                expected_space,
                &actual_spaces,
                visible_spaces,
                animated,
            );
            if observation.verifies_pending_rebuild() {
                self.standin_space.pending.remove(&window_id);
            }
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
            StandInMismatch::Space,
        );
    }

    /// Two-tier rect convergence: the first mismatch rewrites the Spool-owned
    /// window's frame in place; a second consecutive mismatch on the same
    /// presented stand-in takes the destroy-and-rebuild path. Both values are
    /// Spool's own facts, so the real application window is never read.
    fn check_standin_rect(
        &mut self,
        window_id: WindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        actual_spaces: &[SpaceId],
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<WindowId>,
    ) -> RectObservation {
        if animated.contains(&window_id) {
            // The transition timeline presents this cover's rect every tick;
            // Layout Memory is frozen at the pre-transition frame until the
            // landing. There is no stable rect to compare against, and writing
            // the remembered one would fight the timeline — so this pass makes
            // no rect observation at all. Landing restores a comparable rect.
            // Spec.md requires a suppression to stay visible, so the exemption
            // is announced once per episode rather than every tick.
            if self
                .standin_space
                .rect_exemptions_reported
                .insert(window_id)
            {
                self.report_standin_rect_exemption(window_id);
            }
            return RectObservation::Unreadable;
        }
        let Some(expected_rect) = self.cached_rebuild_rect(window_id, expected_space) else {
            // Without a cached layout rect there is nothing to compare
            // against, and the real window's live frame is off limits.
            return RectObservation::Unreadable;
        };
        let Some(actual_rect) = self.standins.standin_window_frame(window_id) else {
            // No Spool-owned frame fact (for example a fake presenter):
            // stay quiet instead of guessing.
            return RectObservation::Unreadable;
        };
        if rectangles_within_tolerance(expected_rect, actual_rect) {
            self.standin_space.rect_deviations.remove(&window_id);
            return RectObservation::Consistent;
        }

        let deviations = {
            let count = self
                .standin_space
                .rect_deviations
                .entry(window_id)
                .or_insert(0);
            *count += 1;
            *count
        };
        if deviations == 1 {
            // First tier: rewrite once through the presenter's rect-write
            // path. Keep the stand-in on screen and its caches intact. A
            // pending rebuild keeps its verification state: if the rewrite
            // does not converge, the next dismissal counts a failed rebuild.
            let content = self.standin_content_to_keep(window_id);
            self.standins.present(window_id, expected_rect, content);
            // The platform re-lays out the controls view with the new size;
            // re-push the cluster so its buttons sit on the right geometry and
            // keep the capabilities already read instead of starting blank.
            self.present_standin_controls(window_id);
            let rebuilds = self
                .standin_space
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

        // Second tier: the frame stayed outside the tolerance after one
        // rewrite, so destroy the stand-in and rebuild it from the cached
        // layout rect like a Space mismatch.
        self.dismiss_misplaced_standin(
            window_id,
            standin_window,
            expected_space,
            actual_spaces.to_vec(),
            visible_spaces.contains(&expected_space),
            StandInMismatch::Rect,
        );
        RectObservation::Dismissed
    }

    fn dismiss_misplaced_standin(
        &mut self,
        window_id: WindowId,
        standin_window: WindowId,
        expected_space: SpaceId,
        actual_spaces: Vec<SpaceId>,
        target_visible: bool,
        mismatch: StandInMismatch,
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
        // Capture the screenshot before dismiss clears it. The snapshot
        // registration is not kept: the rebuild recomputes it from Layout
        // Memory, so a target captured here could only go stale.
        let content = self.standin_content_to_keep(window_id);
        self.standins.dismiss(window_id);
        // The destroyed platform window ended this rect observation round.
        self.standin_space.rect_deviations.remove(&window_id);
        // The rebuild presents a new platform window, so its Space-read
        // episode also starts from zero.
        self.standin_space.space_read_failures.remove(&window_id);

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
            self.abandon_standin_rebuild(window_id, &mut entry, reason);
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
            match self.cached_rebuild_projection(window_id, entry.target_space) {
                Some((rect, snapshot_target)) => {
                    if entry.presented {
                        self.standins.dismiss(window_id);
                        entry.presented = false;
                    }
                    self.standins
                        .present(window_id, rect, entry.content.clone());
                    entry.presented = true;
                    // The rebuild creates a new platform window, which starts
                    // with no control presentation. Re-push the cluster from
                    // the capability state the engine already holds so a
                    // pointer that never moved still sees a live cluster.
                    self.present_standin_controls(window_id);
                    // The rect and the target come from one Layout Memory
                    // projection, so the worker captures a frame with the
                    // stand-in's proportions. Reusing the target captured when
                    // the stand-in was dismissed would keep the old capture
                    // size and stretch the image over the new rect (ADR-0032
                    // constraint 1). No target means the remembered state is
                    // not a proxy any more: register nothing and let the next
                    // layout pass apply its own projection.
                    if let Some(target) = snapshot_target {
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

    /// The rect and snapshot target a rebuild re-presents, read once from the
    /// same Layout Memory projection so the pair cannot come from two
    /// different remembered states. A `None` target means the remembered
    /// state is no longer a snapshot proxy.
    fn cached_rebuild_projection(
        &self,
        window_id: WindowId,
        space: SpaceId,
    ) -> Option<(Rect, Option<SnapshotTarget>)> {
        let memory = self.engine.layout_memory_for_space(space)?;
        let rect = memory.interaction_rect(window_id)?;
        Some((rect, memory.projected_snapshot_target(window_id)))
    }

    /// The content a frame rewrite or rebuild keeps: the last screenshot if
    /// one arrived, otherwise the snapshot-less placeholder (ADR-0025).
    fn standin_content_to_keep(&self, window_id: WindowId) -> StandInContent {
        self.standins
            .standin_content(window_id)
            .unwrap_or(StandInContent::Snapshot(None))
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
            self.present_standin_controls(window_id);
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
    fn report_standin_space_read_failure(
        &mut self,
        window_id: WindowId,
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
            "stand-in Space membership unreadable; expected transient after present (fail-closed, retried next reconcile)"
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
    /// skipped. The exemption is deliberate (the timeline owns the rect), so it
    /// must be filterable by message and window, in the same shape as the
    /// transition and drag suppression diagnostics.
    fn report_standin_rect_exemption(&self, window_id: WindowId) {
        let mut fields = BTreeMap::new();
        fields.insert("windows".into(), window_id.0.to_string());
        fields.insert(
            "reason".into(),
            "the layout transition timeline owns the animating cover's rect until landing".into(),
        );
        self.report_standin_space(
            DiagnosticLevel::Notice,
            "stand-in rect convergence exempted during a layout transition",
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
