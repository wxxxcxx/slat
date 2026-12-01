use super::{ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInLanding};
use crate::{Rect, WindowId};

/// Engine-facing side effects for the snapshot proxy state.
///
/// The concrete Apple window implementation lives in `spool-platform`. The
/// snapshot registration methods let the daemon's coordinator invalidate late
/// worker results without moving that policy into the platform adapter.
pub trait StandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent);
    fn dismiss(&mut self, stand_in: StandIn);
    /// Raise the real window above its stand-in without dismissing the cover.
    /// Maximize uses this to reveal the target before its frame write lands;
    /// the stand-in is dismissed by a later layout/reconcile pass.
    fn reveal_real(&mut self, _stand_in: StandIn) {}
    /// Fade the stand-in control cluster in or out. The band stays resident.
    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {}
    /// Replace what the cluster shows: which buttons exist, which are enabled,
    /// and which one the pointer is on.
    fn present_controls(
        &mut self,
        _stand_in: StandIn,
        _controls: crate::StandInControlsPresentation,
    ) {
    }
    /// Show or close the Control Menu anchored to one stand-in's green
    /// control. `None` closes it; at most one menu is open at a time.
    fn present_control_menu(
        &mut self,
        _stand_in: StandIn,
        _menu: Option<crate::StandInControlMenuPresentation>,
    ) {
    }
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    /// The platform window number Spool owns for a presented stand-in.
    ///
    /// Space reconciliation queries this number with the desktop's existing
    /// window-Space read. Presenters that do not own real platform windows
    /// (fakes) return `None` and are skipped by that reconciliation.
    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<WindowId> {
        None
    }
    /// The frame of the platform window Spool owns for a presented stand-in.
    /// This reads Spool's own window, never the real application window.
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        None
    }
    /// Order every Spool-owned proxy window out and drop it. Shutdown calls
    /// this; `dismiss` only hides, so resuming does not rebuild windows.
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

    /// Start one AppKit-native flight of the stand-in window toward `rect`
    /// (ADR-0044 §3): a single animation interpolating origin and size
    /// together, `duration_ms` long. The caller cancels any running flight
    /// first; the completion callback only registers the fact — the engine
    /// loop boundary drains it (`drain_completed_stand_in_animations`).
    /// Presenters without platform windows do nothing.
    ///
    /// Returns whether the flight actually started. `false` means no
    /// completion will ever fire — the caller must emit its failure
    /// diagnostic and drop the flight state so a later pass re-routes from
    /// live facts instead of waiting forever (failures must stay visible,
    /// engineering rule 5).
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _rect: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }

    /// Cancel a stand-in's in-flight AppKit animation without moving it.
    /// Every new flight and every endpoint commit calls this first: the
    /// spike proved a plain frame write does not interrupt a running
    /// animation, so cancel must be explicit (ADR-0044 §2).
    fn cancel_stand_in_animation(&mut self, _stand_in: StandIn) {}

    /// The stand-ins whose AppKit animation completed since the last drain.
    /// Completions from canceled or superseded flights are filtered here;
    /// presenters without real animations answer the empty list.
    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        Vec::new()
    }
}
