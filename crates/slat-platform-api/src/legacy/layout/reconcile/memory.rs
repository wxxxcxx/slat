use super::super::containment::WindowTileState;
use super::super::effect::LayoutEffect;
use crate::legacy::{LogicalWindowId, Rect, Size, SnapshotTarget, WindowLimits};

pub type LayoutMemory = slat_core::LayoutMemory<LayoutEffect, WindowLimits>;

/// Presentation-facing projections over the core layout memory.
///
/// The core stores only neutral per-window records; these methods expose the
/// cover/offscreen vocabulary the layout pass and daemon still speak.
pub trait LayoutMemoryExt {
    /// Windows whose last applied effect parked the real window offscreen.
    /// Rescue uses this projection instead of introducing a second parked-state
    /// record.
    fn parked_window_ids(&self) -> Vec<LogicalWindowId>;

    fn parks_real_window(&self, window_id: LogicalWindowId) -> bool;

    /// The remembered offscreen frame for a window parked by Maximize or an
    /// oversized proxy. Returns `None` for a window whose real frame is visible.
    fn parked_frame(&self, window_id: LogicalWindowId) -> Option<Rect>;

    /// Every window this engine parked, with the offscreen frame it parked at.
    /// The hot-plug rescue reads this projection instead of a second parked
    /// record (Spec §5.2 step 1).
    fn parked_frames(&self) -> Vec<(LogicalWindowId, Rect)>;

    /// Rewrite the remembered offscreen frame of a window this engine parked.
    ///
    /// Only the offscreen edge moves: the effect keeps its variant and, for a
    /// Snapshot Proxy, the target it projects. Returns `false` when the window
    /// is not parked, so a caller cannot turn a visible window into a parked
    /// one through this seam.
    fn reanchor_parked_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool;

    fn interaction_rect(&self, window_id: LogicalWindowId) -> Option<Rect>;

    /// Whether the window currently has a stand-in covering it.
    fn has_standin_proxy(&self, window_id: LogicalWindowId) -> bool;

    /// The snapshot target the window's remembered layout projection implies.
    ///
    /// This is the same projection `prepare_effect` registers during a layout
    /// pass, so a stand-in rebuilt outside that pass must read its target here
    /// instead of reusing whatever was registered when the stand-in was
    /// dismissed. `None` means the remembered state is not a proxy any more.
    fn projected_snapshot_target(&self, window_id: LogicalWindowId) -> Option<SnapshotTarget>;

    /// The last projected window state, used by Maximize to restore a
    /// floating target's original Normal or proxy presentation on exit.
    fn state_for_window(&self, window_id: LogicalWindowId) -> Option<WindowTileState>;

    /// Record that a gesture-owned settlement left `window_id` as a resident
    /// Snapshot Proxy at `proxy_rect` (Split Handle drag release). Clears the
    /// same confirmations as a layout-pass landing so reconcile converges on
    /// the new proxy rect instead of pulling the cover back.
    fn record_resident_proxy(
        &mut self,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    );
}

impl LayoutMemoryExt for LayoutMemory {
    fn parked_window_ids(&self) -> Vec<LogicalWindowId> {
        self.hidden_window_ids()
    }

    fn parks_real_window(&self, window_id: LogicalWindowId) -> bool {
        self.hides_real_window(window_id)
    }

    fn parked_frame(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.hidden_frame(window_id)
    }

    fn parked_frames(&self) -> Vec<(LogicalWindowId, Rect)> {
        self.hidden_frames()
    }

    fn reanchor_parked_window(&mut self, window_id: LogicalWindowId, frame: Rect) -> bool {
        self.reanchor_hidden_window(window_id, frame)
    }

    fn interaction_rect(&self, window_id: LogicalWindowId) -> Option<Rect> {
        self.visible_rect(window_id)
    }

    fn has_standin_proxy(&self, window_id: LogicalWindowId) -> bool {
        matches!(
            self.applied(window_id),
            Some(LayoutEffect::SnapshotProxy { .. })
        )
    }

    fn projected_snapshot_target(&self, window_id: LogicalWindowId) -> Option<SnapshotTarget> {
        self.applied(window_id)?.snapshot_target()
    }

    fn state_for_window(&self, window_id: LogicalWindowId) -> Option<WindowTileState> {
        match self.applied(window_id)? {
            LayoutEffect::PlaceRealWindow(frame) => Some(WindowTileState::Normal { frame }),
            effect @ LayoutEffect::SnapshotProxy { .. } => Some(effect.to_state()),
            LayoutEffect::ParkedRealWindow { .. } => None,
        }
    }

    fn record_resident_proxy(
        &mut self,
        window_id: LogicalWindowId,
        proxy_rect: Rect,
        offscreen_rect: Rect,
        target_aspect_ratio: f64,
        best_capture_size: Size,
    ) {
        self.record_applied(
            window_id,
            LayoutEffect::SnapshotProxy {
                proxy_rect,
                offscreen_rect,
                target_aspect_ratio,
                best_capture_size,
            },
        );
    }
}

pub(in crate::legacy::layout) fn in_place(effect: LayoutEffect, live_frame: Option<Rect>) -> bool {
    slat_core::layout_in_place(effect, live_frame)
}
