//! Stand-in presentation and snapshot-target values.

use crate::{Rect, Size, WindowId, WindowScreenshot};

pub type StandIn = WindowId;

/// What a stand-in shows. There is a single content kind: a snapshot that may
/// not have arrived yet. `Snapshot(None)` means "keep the previous frame if
/// there is one; otherwise show the backdrop and badge".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandInContent {
    Snapshot(Option<WindowScreenshot>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapshotTarget {
    pub target_aspect_ratio: f64,
    pub best_capture_size: Size,
}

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
}
