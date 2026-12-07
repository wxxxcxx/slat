use crate::engine_host::ControlGrace;
use spool_domain::{
    ProxyInventory, Rect, SnapshotTarget, StandInContent, StandInLanding, StandInPresenter,
    StandInWrite, WindowId,
};
use std::collections::BTreeSet;

pub(crate) trait EngineStandIns: StandInPresenter {
    fn start(&mut self);
    fn stop(&mut self);
    fn drain_events(&mut self);
    fn dismiss_all(&mut self);
    /// Destroy one proxy window and forget its presentation. Only the paths
    /// that must drop the platform window call this: the ADR-0024 wrong-Space
    /// rebuild (a resident proxy cannot be re-bound by ordering it in again)
    /// and a window that left management. `dismiss` hides and keeps both.
    fn retire_standin(&mut self, window_id: WindowId) {
        self.dismiss(window_id);
    }
    /// Settle a finished presentation from live facts (ADR-0038 §5).
    ///
    /// `Hide` withdraws the cover; `KeepShown` leaves it up because the real
    /// window cannot be shown at the target (or that cannot be proven). The
    /// returned landing lets the caller retry a `KeepShown` on a later pass.
    /// Presenters without fact ports fall back to dismissal.
    fn settle(&mut self, window_id: WindowId, _write: StandInWrite) -> StandInLanding {
        self.dismiss(window_id);
        StandInLanding::Hide
    }
    /// Destroy the platform proxy windows after the shutdown pass has hidden
    /// them. Pause/Stage Manager paths keep using `dismiss_all` (hide only).
    fn retire_all(&mut self) {}
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>);
    fn set_visible_windows(&mut self, _visible: &BTreeSet<WindowId>) {}
    fn stand_in_at(&self, _point: spool_domain::Point) -> Option<WindowId> {
        None
    }
    /// The presented rect of one stand-in, used for control layout and reveal.
    fn stand_in_rect(&self, _window_id: WindowId) -> Option<Rect> {
        None
    }
    /// The Spool-owned platform window number for one presented stand-in, for
    /// the z-order guard before dispatching a control action.
    fn standin_window_number(&self, _window_id: WindowId) -> Option<WindowId> {
        None
    }
    /// Every presented stand-in, so capability probing can visit them.
    fn presented_windows(&self) -> Vec<WindowId> {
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
    fn set_transition_resize_parking_suppressed(&mut self, _windows: &BTreeSet<WindowId>) {}
    /// Every presented stand-in as `(engine window id, Spool-owned platform
    /// window number)`. Space reconciliation reads the platform window's actual
    /// Spaces from this number; stand-ins without a platform window are absent.
    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        Vec::new()
    }
    /// The content a presented stand-in currently shows, captured before
    /// `dismiss` clears the screenshot cache.
    fn standin_content(&self, _window_id: WindowId) -> Option<StandInContent> {
        None
    }
    /// The snapshot target registered for a presented stand-in, so a rebuild
    /// can resume background capture.
    fn standin_snapshot_target(&self, _window_id: WindowId) -> Option<SnapshotTarget> {
        None
    }
    /// The frame of the Spool-owned platform window for one presented stand-in.
    /// Rect mismatch convergence (standin-space/02) and the focus ring read
    /// this; Space reconciliation itself needs only the window number.
    fn standin_window_frame(&self, _window_id: WindowId) -> Option<Rect> {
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
