use super::runtime::SnapshotRuntime;
use crate::engine_host::ControlGrace;
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, Rect, SnapshotTarget, StandIn, StandInPresenter,
    WindowId, WindowReading, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct ManagedStandIns {
    pub(super) presenter: Box<dyn StandInPresenter>,
    pub(super) snapshots: Box<dyn SnapshotRuntime>,
    pub(super) writer: Box<dyn WindowWriting>,
    /// Live window facts for the landing decision (`settle`). Read failures
    /// keep the cover up, so no fact is ever inferred from absence.
    pub(super) window_reading: Box<dyn WindowReading>,
    /// Display and Space facts for the landing decision.
    pub(super) display_reading: Box<dyn DisplayAndSpaceReading>,
    pub(super) presented_rects: BTreeMap<WindowId, Rect>,
    pub(super) snapshot_targets: BTreeMap<WindowId, (u64, SnapshotTarget)>,
    pub(super) active_worker_targets: BTreeSet<WindowId>,
    pub(super) visible_windows: BTreeSet<WindowId>,
    pub(super) last_screenshots: BTreeMap<WindowId, spool_domain::WindowScreenshot>,
    pub(super) next_generation: u64,
    /// Windows whose stand-in must not order front while a control action's
    /// grace period is open. Their rects and screenshots are still tracked so
    /// the cover reappears unchanged if the action fails. A live handle into
    /// the engine's own fact: asking it replaces the old pushed copy.
    pub(super) control_grace: ControlGrace,
    /// The same suppression for windows a layout transition animates
    /// (ADR-0041): the timeline's per-tick drift must not park the parked
    /// real window mid-animation. A separate owner from the drag set.
    pub(super) transition_resize_parking_suppressed: BTreeSet<WindowId>,
    /// The `standin-space` diagnostic sink for suppressed parking and other
    /// presentation decisions this wrapper makes on the engine's behalf.
    pub(super) diagnostics: Box<dyn DiagnosticsReporting>,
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
            next_generation: 0,
            control_grace: ControlGrace::empty(),
            transition_resize_parking_suppressed: BTreeSet::new(),
            diagnostics,
        }
    }

    pub(super) fn next_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    /// Drop every presentation fact this wrapper keeps about one stand-in.
    /// Returns whether a stand-in was actually presented and therefore needs
    /// the presenter to take it off screen.
    ///
    /// The last screenshot deliberately survives: the real window still exists,
    /// so a later present without a fresh capture shows the old one instead of
    /// blank glass (Item #170). `forget_managed_window` is the only path that
    /// drops it, and only a window that left management takes it.
    ///
    /// Shared by `dismiss`/`retire` (the cover goes away), `settle`'s `Hide`
    /// branch (the real window is provably there) and `retain_presented`.
    pub(super) fn forget_presentation(&mut self, stand_in: StandIn) -> bool {
        self.unregister_snapshot(stand_in);
        self.visible_windows.remove(&stand_in);
        self.presented_rects.remove(&stand_in).is_some()
    }

    /// Drop the screenshot cache too: the real window is no longer managed, so
    /// no later present can legitimately reuse its picture.
    pub(super) fn forget_managed_window(&mut self, stand_in: StandIn) {
        self.forget_presentation(stand_in);
        self.last_screenshots.remove(&stand_in);
    }

    /// Drop one window from the visible set without the worker bookkeeping a
    /// visibility sync also rewrites. Tests use it to reproduce the window a
    /// sync omits while its worker is still asking for a resize (Item #170).
    #[cfg(test)]
    pub(super) fn forget_visible_window_for_test(&mut self, window_id: WindowId) {
        self.visible_windows.remove(&window_id);
    }

    #[cfg(test)]
    pub(super) fn generation_for(&self, window_id: WindowId) -> Option<u64> {
        self.snapshot_targets
            .get(&window_id)
            .map(|(generation, _)| *generation)
    }
}
