use crate::engine_host::ControlGrace;
use spool_domain::{
    LogicalWindowId, ProxyInventory, Rect, SnapshotTarget, SpaceId, StandIn, StandInContent,
    StandInLanding, StandInMode, StandInPresenter, StandInWrite, WindowId,
};
use std::collections::BTreeSet;

pub(crate) trait EngineStandIns: StandInPresenter {
    fn start(&mut self);
    fn stop(&mut self);
    fn drain_events(&mut self);
    fn dismiss_all(&mut self);
    /// Tell the stand-in host the active surface binding for a logical window.
    fn bind_identity(&mut self, _logical: LogicalWindowId, _surface: WindowId) {}
    /// Move an existing stand-in's surface binding to a new OS surface
    /// without destroying or rebuilding the presented proxy.
    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.bind_identity(logical, new_surface);
    }
    /// Forget the surface binding for a logical window that left management.
    fn unbind_identity(&mut self, _logical: LogicalWindowId) {}
    /// Settle a finished presentation from live facts (ADR-0038 §5).
    ///
    /// `Hide` withdraws the cover; `KeepShown` leaves it up because the real
    /// window cannot be shown at the target (or that cannot be proven). The
    /// returned landing lets the caller retry a `KeepShown` on a later pass.
    /// Presenters without fact ports fall back to dismissal.
    fn settle(&mut self, window_id: LogicalWindowId, _write: StandInWrite) -> StandInLanding {
        self.dismiss(window_id);
        StandInLanding::Hide
    }
    /// Destroy the platform proxy windows after the shutdown pass has hidden
    /// them. Pause/Stage Manager paths keep using `dismiss_all` (hide only).
    fn retire_all(&mut self) {}
    fn retain_presented(&mut self, keep: &BTreeSet<LogicalWindowId>);
    /// Move an already-shown stand-in window to `target_space` directly
    /// (ADR-0024 amendment). False when absent or when the platform move
    /// readback fails, so the caller falls back to retire + PendingRebuild.
    fn move_standin_to_space(&mut self, window_id: LogicalWindowId, target_space: SpaceId) -> bool {
        StandInPresenter::move_to_space(self, window_id, target_space)
    }
    /// Present a stand-in directly on `target_space` without flashing the
    /// active Space (ADR-0024 zero-flash sequence).
    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        StandInPresenter::present_on_space(self, stand_in, target_space, rect, mode, content)
    }
    /// Re-order the presented proxies whose windows belong to a currently
    /// visible Space. Only already-shown proxies are touched.
    fn order_in_visible_standins(&mut self, visible: &BTreeSet<LogicalWindowId>) {
        let targets = self
            .presented_windows()
            .into_iter()
            .filter(|logical| visible.contains(logical))
            .collect::<Vec<_>>();
        for logical in targets {
            self.order_in_standin(logical);
        }
    }
    fn set_visible_windows(&mut self, _visible: &BTreeSet<LogicalWindowId>) {}
    /// Remember the snapshot target for a stand-in without starting capture.
    /// Background-Space pre-layout uses this so SCK is not asked for a window
    /// whose Space is not current (it would return a fully transparent frame).
    /// When the Space becomes visible, `set_visible_windows` registers capture.
    fn register_deferred_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn stand_in_at(&self, _point: spool_domain::Point) -> Option<LogicalWindowId> {
        None
    }
    /// The presented rect of one stand-in, used for control layout and reveal.
    fn stand_in_rect(&self, _window_id: LogicalWindowId) -> Option<Rect> {
        None
    }
    /// The Spool-owned platform window number for one presented stand-in, for
    /// the z-order guard before dispatching a control action.
    fn standin_window_number(&self, _window_id: LogicalWindowId) -> Option<WindowId> {
        None
    }
    /// Every presented stand-in, so capability probing can visit them.
    fn presented_windows(&self) -> Vec<LogicalWindowId> {
        Vec::new()
    }
    /// Bind the live handle to the Control Action Grace fact. Called once at
    /// engine construction; presenters that never ask the fact keep the
    /// default no-op. Asking the shared fact replaces the old pushed copy:
    /// there is no sync step to forget.
    fn bind_control_grace(&mut self, _grace: ControlGrace) {}
    /// The same suppression for windows in an active layout animation
    /// (ADR-0041, ADR-0044): a window whose stand-in is being animated by
    /// AppKit (or drifted by the legacy timeline, ticket 04 retires it) must
    /// not have its parked-offscreen real window parked again mid-animation.
    /// The condition this set represents was "timeline advancing" and is now
    /// "AppKit animation in flight". The two sets are
    /// independent owners — ending one presentation never lifts the other's
    /// suppression. Passing an empty set restores the linkage.
    fn set_transition_resize_parking_suppressed(&mut self, _windows: &BTreeSet<LogicalWindowId>) {}
    /// The Split Handle drag's own parking suppression (split-handle-polish
    /// ticket 01). Independent of the transition set above: that one is
    /// rewritten at every layout boundary and would otherwise lift this one
    /// whenever a drag paused with no animation in flight.
    fn set_split_handle_follow_suppressed(&mut self, _windows: &BTreeSet<LogicalWindowId>) {}
    /// The Split Handle drag's current suppression set, for the regression
    /// tests that pin "the release alone lifts it".
    #[cfg(test)]
    fn split_handle_follow_suppressed(&self) -> BTreeSet<LogicalWindowId> {
        BTreeSet::new()
    }
    /// The Slot Drag's own parking suppression for its lifted source window
    /// (`window-drag-redesign` §2.2), independent of the two sets above for
    /// the same reason: neither of them outlives the layout boundary that
    /// rewrites it, and the lifted cover must keep its parked real window.
    fn set_slot_drag_follow_suppressed(&mut self, _windows: &BTreeSet<LogicalWindowId>) {}
    /// The Slot Drag's current suppression set, for the regression tests.
    #[cfg(test)]
    fn slot_drag_follow_suppressed(&self) -> BTreeSet<LogicalWindowId> {
        BTreeSet::new()
    }
    /// Move a stand-in the Split Handle drag follows and record the new rect
    /// as its presented one. Unlike `set_stand_in_frame` (a timeline's
    /// per-tick drift, whose endpoint `presented_rects` must keep), a follow
    /// has no timeline: its frame *is* the endpoint, so a snapshot worker's
    /// `Ready` re-presenting at the recorded rect lands on the current drag
    /// position instead of dragging the cover back to its pre-drag rect.
    fn follow_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        self.set_stand_in_frame(stand_in, rect)
    }
    /// Every presented stand-in as `(logical window id, Spool-owned platform
    /// window number)`. Space reconciliation reads the platform window's actual
    /// Spaces from this number; stand-ins without a platform window are absent.
    fn presented_standins(&self) -> Vec<(LogicalWindowId, WindowId)> {
        Vec::new()
    }
    /// The content a presented stand-in currently shows. Captured before a
    /// retire, and still available after a dismiss: dismissal keeps the
    /// screenshot cache (Item #170).
    fn standin_content(&self, _window_id: LogicalWindowId) -> Option<StandInContent> {
        None
    }
    /// The snapshot target registered for a presented stand-in, so a rebuild
    /// can resume background capture.
    fn standin_snapshot_target(&self, _window_id: LogicalWindowId) -> Option<SnapshotTarget> {
        None
    }
    /// The frame of the Spool-owned platform window for one presented stand-in.
    /// Rect mismatch convergence (standin-space/02) and the focus ring read
    /// this; Space reconciliation itself needs only the window number.
    fn standin_window_frame(&self, _window_id: LogicalWindowId) -> Option<Rect> {
        None
    }
    /// Every resident proxy, shown or hidden, with its presence and platform
    /// window number. This is the diagnostic counterpart of
    /// `presented_windows`: a hidden proxy is counted here and appears nowhere
    /// in `presented_*` (ADR-0038 §5).
    #[allow(dead_code)]
    fn proxy_inventory(&self) -> ProxyInventory {
        ProxyInventory::default()
    }
}
