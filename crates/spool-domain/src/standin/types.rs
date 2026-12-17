use crate::{LogicalWindowId, Size, WindowScreenshot};

pub type StandIn = LogicalWindowId;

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

/// Presence of one resident proxy window (ADR-0038 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProxyFacts {
    pub window_id: LogicalWindowId,
    /// Whether the proxy is on screen (`Shown`); `false` is `Hidden`.
    pub shown: bool,
    /// The Spool-owned platform window number, once the WindowServer assigned
    /// one. A never-shown proxy may still answer `None`.
    pub window_number: Option<LogicalWindowId>,
}

/// The resident proxy windows one presenter owns, shown or hidden.
///
/// `resident` counts existence and `shown` counts presence, so a hidden proxy
/// stays in the inventory. Only retirement removes one. Presentation facts
/// (`presented_windows`, `presented_standins`, `stand_in_at`) cover shown
/// proxies only, which is what keeps a hidden proxy out of click routing and
/// Space reconciliation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyInventory {
    pub resident: usize,
    pub shown: usize,
    pub proxies: Vec<ProxyFacts>,
}
