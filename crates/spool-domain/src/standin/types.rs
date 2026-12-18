use crate::{LogicalWindowId, Size, WindowScreenshot};

pub type StandIn = LogicalWindowId;

/// How a stand-in is styled. A transitioning stand-in shows the capture sharp
/// with no traffic lights, title band or resident chrome; a resident stand-in
/// keeps the sharp picture with its resident chrome and controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StandInMode {
    Transition,
    #[default]
    Resident,
}

/// What a stand-in shows.
///
/// `Snapshot(Some(shot))` renders the capture; `Snapshot(None)` keeps the
/// current frame (for example a geometry refresh while a capture is in
/// flight); `Blank` explicitly clears the picture layer for a capture failure,
/// so a stale frame is never reused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandInContent {
    Snapshot(Option<WindowScreenshot>),
    Blank,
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
