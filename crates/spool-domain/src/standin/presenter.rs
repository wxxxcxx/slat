use super::{ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInLanding, StandInMode};
use crate::{LogicalWindowId, Rect, SpaceId};

/// Engine-facing side effects for the snapshot proxy state.
///
/// The concrete Apple window implementation lives in `spool-platform`. The
/// snapshot registration methods let the daemon's coordinator invalidate late
/// worker results without moving that policy into the platform adapter.
pub trait StandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent);
    /// Move an already-shown Spool-owned stand-in window to `target_space`
    /// directly (ADR-0024 amendment). Returns `true` only when the platform
    /// readback confirms the window now belongs to `target_space` alone.
    fn move_to_space(&mut self, _stand_in: StandIn, _target_space: SpaceId) -> bool {
        false
    }
    /// Present a stand-in directly on a non-active `target_space` without
    /// flashing the active Space (ADR-0024 zero-flash sequence). Returns
    /// `false` when the platform cannot verify the move; the presenter then
    /// retires any window it created.
    fn present_on_space(
        &mut self,
        _stand_in: StandIn,
        _target_space: SpaceId,
        _rect: Rect,
        _mode: StandInMode,
        _content: StandInContent,
    ) -> bool {
        false
    }
    /// Change a stand-in's visual mode in place without retiring or rebuilding
    /// its proxy window.
    fn set_mode(&mut self, _stand_in: StandIn, _mode: StandInMode) {}
    fn dismiss(&mut self, stand_in: StandIn);
    /// Raise an already-shown resident proxy window on its visible Space
    /// without changing its rect, content or Space binding. Used when a Space
    /// switch may have hidden a `Transient` window.
    fn order_in_standin(&mut self, _stand_in: StandIn) {}
    /// Withdraw a stand-in whose real window has just been restored, fading
    /// its opacity to zero over `duration_ms`. `dismiss` stays the immediate
    /// hide every non-restore path uses (Space switch, tiling off, shutdown,
    /// retire); presenters without fade support fall back to it.
    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        let _ = duration_ms;
        self.dismiss(stand_in);
    }
    /// Destroy the proxy window and forget its instance. Dismissal only hides
    /// (ADR-0038 §5), so only three paths retire: daemon shutdown, the ADR-0024
    /// wrong-Space rebuild (a resident window keeps the Space it was ordered in
    /// on, and re-ordering it in cannot move it to another Space), and a window
    /// that left management.
    ///
    /// Presenters without resident proxy windows fall back to dismissal, which
    /// was the only destruction path before the resident proxy existed.
    fn retire(&mut self, stand_in: StandIn) {
        self.dismiss(stand_in);
    }
    /// Raise the real window above its stand-in without dismissing the cover.
    /// Maximize uses this to reveal the target before its frame write lands;
    /// the stand-in is dismissed by a later layout/reconcile pass.
    fn reveal_real(&mut self, _stand_in: StandIn) {}
    /// Fade the stand-in control cluster and its title band in or out.
    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {}
    /// Replace what the cluster shows: which buttons exist, which are enabled,
    /// and which one the pointer is on.
    fn present_controls(
        &mut self,
        _stand_in: StandIn,
        _controls: crate::StandInControlsPresentation,
    ) {
    }
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    /// The platform window number Spool owns for a presented stand-in.
    ///
    /// Space reconciliation queries this number with the desktop's existing
    /// window-Space read. Presenters that do not own real platform windows
    /// (fakes) return `None` and are skipped by that reconciliation.
    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<LogicalWindowId> {
        None
    }
    /// The frame of the platform window Spool owns for a presented stand-in.
    /// This reads Spool's own window, never the real application window.
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        None
    }
    /// Order every Spool-owned proxy window out and drop it. Shutdown calls
    /// this; `dismiss` and `retire` keep every other window resident, so
    /// resuming does not rebuild windows.
    fn retire_all(&mut self) {}
    /// Every resident proxy, shown or hidden, with its presence and platform
    /// window number (ADR-0038 §5). Presenters without proxy windows answer the
    /// empty inventory, which is also what a presenter that never presented
    /// reports.
    fn proxy_inventory(&self) -> ProxyInventory {
        ProxyInventory::default()
    }
    /// Settle a finished presentation from the facts that decided its landing.
    ///
    /// `Hide` keeps the historical dismissal for presenters that have no
    /// resident proxy; `KeepShown` leaves the cover up. The platform presenter
    /// overrides both: `Hide` orders the resident proxy out without dropping it
    /// (ADR-0038 §5), so the same window is reused.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        if landing == StandInLanding::Hide {
            self.dismiss(stand_in);
        }
    }

    /// Begin one frame timeline for a stand-in (ADR-0046 as amended by Item
    /// #155, ADR-0047 Amendment). The engine owns the episode deadline and
    /// hands the in-flight geometry to the platform animator. `target` is the
    /// rect the timeline heads for; it is recorded so a `present` at that
    /// rect is recognized as the episode's own endpoint bookkeeping rather
    /// than a competing frame command.
    fn begin_stand_in_frame_timeline(&mut self, _stand_in: StandIn, _target: Rect) {}

    /// Write one exact frame directly. Used for takeoff placement, the exact
    /// landing write and Split Handle drag tracking; in-flight transitions use
    /// [`Self::animate_stand_in_frame`]. Returns whether a proxy window was
    /// there to take the frame; `false` makes the caller stop the timeline and
    /// report once (failures stay visible, engineering rule 5).
    fn set_stand_in_frame(&mut self, _stand_in: StandIn, _rect: Rect) -> bool {
        true
    }

    /// Hand one stand-in transition to AppKit's window animator instead of
    /// driving `setFrame` on the engine tick. The platform fixes the window at
    /// its current frame to cancel any in-flight animation, then animates to
    /// `target` over `duration_ms` with the owner-accepted ease-out curve.
    /// Returns whether a proxy window was there to take the animation.
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }

    /// Animate a stand-in's frame and optionally its opacity (`0.0..=1.0`) in
    /// the same AppKit animation group so push-out/pull-back fades stay
    /// synchronized with window motion.
    fn animate_stand_in_frame_with_opacity(
        &mut self,
        stand_in: StandIn,
        target: Rect,
        duration_ms: u64,
        _target_alpha: Option<f64>,
    ) -> bool {
        self.animate_stand_in_frame(stand_in, target, duration_ms)
    }

    /// End a stand-in's frame timeline bookkeeping (landed, cancelled or
    /// interrupted). The cover stays where the last platform write or
    /// in-flight animation left it.
    fn end_stand_in_frame_timeline(&mut self, _stand_in: StandIn) {}

    /// Set a stand-in window's opacity (`0.0..=1.0`). The Slot Drag lift uses
    /// it to make the followed cover slightly translucent
    /// (`.scratch/window-drag-redesign/spec.md` §2.2) and to restore it before
    /// the landing. Presenters without a window of their own ignore it.
    fn set_stand_in_opacity(&mut self, _stand_in: StandIn, _alpha: f64) {}
}
