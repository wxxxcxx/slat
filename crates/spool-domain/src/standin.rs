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
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}
