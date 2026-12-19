//! Main-thread owner of stand-in windows and background snapshot generations.

use super::runtime::SnapshotRuntime;
use crate::engine_host::ControlGrace;
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, LogicalWindowId, Rect, SnapshotTarget, StandIn,
    StandInMode, StandInPresenter, WindowId, WindowReading, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};

/// Convert the platform presenter's `LogicalWindowId` encoding of a platform
/// window number back to the surface handle the engine uses.
pub(super) fn platform_window_number(number: LogicalWindowId) -> Option<WindowId> {
    u32::try_from(number.0).ok().map(WindowId)
}

pub(crate) struct ManagedStandIns {
    pub(super) presenter: Box<dyn StandInPresenter>,
    pub(super) snapshots: Box<dyn SnapshotRuntime>,
    pub(super) writer: Box<dyn WindowWriting>,
    /// Live window facts for the landing decision (`settle`). Read failures
    /// keep the cover up, so no fact is ever inferred from absence.
    pub(super) window_reading: Box<dyn WindowReading>,
    /// Display and Space facts for the landing decision.
    pub(super) display_reading: Box<dyn DisplayAndSpaceReading>,
    pub(super) presented_rects: BTreeMap<LogicalWindowId, Rect>,
    pub(super) snapshot_targets: BTreeMap<LogicalWindowId, (u64, SnapshotTarget)>,
    pub(super) active_worker_targets: BTreeSet<LogicalWindowId>,
    pub(super) visible_windows: BTreeSet<LogicalWindowId>,
    pub(super) last_screenshots: BTreeMap<LogicalWindowId, spool_domain::WindowScreenshot>,
    /// One bounded capture-failure Notice per window and failure episode: the
    /// worker re-sends `Unavailable` every refresh, so only the first one of a
    /// keep-last-snapshot episode is reported. Cleared by a fresh `Ready`.
    pub(super) capture_failure_reported: BTreeSet<LogicalWindowId>,
    /// One bounded blank-frame Notice per window and blank-episode: cleared by
    /// the next visible `Ready`.
    pub(super) blank_frame_reported: BTreeSet<LogicalWindowId>,
    /// Per-stand-in visual mode; absent means `Resident`. Ticket 03 reads this
    /// owner to route discrete animations; Ticket 02 keeps it cleared on
    /// `retire` so a rebound stand-in starts Resident.
    pub(super) modes: BTreeMap<LogicalWindowId, StandInMode>,
    /// The active surface each logical window is presented on, pushed by the
    /// engine's identity registry at registration and removal.
    pub(super) surface_by_logical: BTreeMap<LogicalWindowId, WindowId>,
    pub(super) logical_by_surface: BTreeMap<WindowId, LogicalWindowId>,
    pub(super) next_generation: u64,
    /// Windows whose stand-in must not order front while a control action's
    /// grace period is open. Their rects and screenshots are still tracked so
    /// the cover reappears unchanged if the action fails. A live handle into
    /// the engine's own fact: asking it replaces the old pushed copy.
    pub(super) control_grace: ControlGrace,
    /// The same suppression for windows a layout transition animates
    /// (ADR-0041): the timeline's per-tick drift must not park the parked
    /// real window mid-animation. A separate owner from the drag set.
    pub(super) transition_resize_parking_suppressed: BTreeSet<LogicalWindowId>,
    /// The same suppression for windows a Split Handle drag follows
    /// (split-handle-polish ticket 01). A third, independent owner: the
    /// transition set is rewritten by every layout boundary, so the drag
    /// keeps its own set or a drag pause would let the snapshot worker's
    /// `ResizeRequest` park the real window behind the held gesture.
    pub(super) split_handle_follow_suppressed: BTreeSet<LogicalWindowId>,
    /// The same suppression for the source window a Slot Drag lifts
    /// (`window-drag-redesign` §2.2). A fourth, independent owner with the
    /// same reason to exist as the Split Handle set above.
    pub(super) slot_drag_follow_suppressed: BTreeSet<LogicalWindowId>,
    /// The `standin-space` diagnostic sink for suppressed parking and other
    /// presentation decisions this wrapper makes on the engine's behalf.
    pub(super) diagnostics: Box<dyn DiagnosticsReporting>,
    /// Configured fade-out duration for visible restores (`0` hides at once).
    pub(super) standin_fade_out_duration_ms: u32,
}

impl ManagedStandIns {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        presenter: Box<dyn StandInPresenter>,
        snapshots: Box<dyn SnapshotRuntime>,
        writer: Box<dyn WindowWriting>,
        window_reading: Box<dyn WindowReading>,
        display_reading: Box<dyn DisplayAndSpaceReading>,
        diagnostics: Box<dyn DiagnosticsReporting>,
        standin_fade_out_duration_ms: u32,
    ) -> Self {
        Self {
            presenter,
            snapshots,
            writer,
            window_reading,
            display_reading,
            presented_rects: BTreeMap::new(),
            snapshot_targets: BTreeMap::new(),
            active_worker_targets: BTreeSet::new(),
            visible_windows: BTreeSet::new(),
            last_screenshots: BTreeMap::new(),
            capture_failure_reported: BTreeSet::new(),
            blank_frame_reported: BTreeSet::new(),
            modes: BTreeMap::new(),
            surface_by_logical: BTreeMap::new(),
            logical_by_surface: BTreeMap::new(),
            next_generation: 0,
            control_grace: ControlGrace::empty(),
            transition_resize_parking_suppressed: BTreeSet::new(),
            split_handle_follow_suppressed: BTreeSet::new(),
            slot_drag_follow_suppressed: BTreeSet::new(),
            diagnostics,
            standin_fade_out_duration_ms,
        }
    }

    pub(super) fn next_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    pub(super) fn surface_for(&self, logical: LogicalWindowId) -> Option<WindowId> {
        if let Some(surface) = self.surface_by_logical.get(&logical).copied() {
            return Some(surface);
        }
        #[cfg(test)]
        {
            u32::try_from(logical.0).ok().map(WindowId)
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    pub(super) fn logical_for(&self, surface: WindowId) -> Option<LogicalWindowId> {
        if let Some(logical) = self.logical_by_surface.get(&surface).copied() {
            return Some(logical);
        }
        #[cfg(test)]
        {
            Some(LogicalWindowId(u64::from(surface.0)))
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    /// Drop every presentation fact this wrapper keeps about one stand-in.
    /// Returns whether a stand-in was actually presented and therefore needs
    /// the presenter to take it off screen.
    ///
    /// The last screenshot deliberately survives: the real window still exists,
    /// so a later present without a fresh capture shows the old one instead of
    /// blank glass (Item #170). `retain_presented` and a retire-all are the only
    /// paths that drop it, and only because the window stopped being managed.
    ///
    /// Shared by `dismiss`/`retire` (the cover goes away), `settle`'s `Hide`
    /// branch (the real window is provably there) and `retain_presented`.
    pub(super) fn forget_presentation(&mut self, stand_in: StandIn) -> bool {
        self.unregister_snapshot(stand_in);
        self.visible_windows.remove(&stand_in);
        self.capture_failure_reported.remove(&stand_in);
        self.blank_frame_reported.remove(&stand_in);
        self.presented_rects.remove(&stand_in).is_some()
    }

    /// Drop one window from the visible set without the worker bookkeeping a
    /// visibility sync also rewrites. Tests use it to reproduce the window a
    /// sync omits while its worker is still asking for a resize (Item #170).
    #[cfg(test)]
    pub(super) fn forget_visible_window_for_test(&mut self, window_id: LogicalWindowId) {
        self.visible_windows.remove(&window_id);
    }

    #[cfg(test)]
    pub(super) fn generation_for(&self, window_id: LogicalWindowId) -> Option<u64> {
        self.snapshot_targets
            .get(&window_id)
            .map(|(generation, _)| *generation)
    }
}
