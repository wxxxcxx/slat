//! Semantic stand-in values crossing the `StandInHostPort` seam.
//!
//! These are the presentation-facing values the daemon and the eventual
//! implementation-package host both speak; no platform objects live here.

use crate::capture::WindowScreenshot;
use crate::controls::StandInControl;
use slat_core::{LogicalWindowId, Rect, Size};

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
/// flight). There is no clear variant: a stand-in can only install pictures,
/// never delete the last valid one.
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
    /// The Slat-owned platform window number, once the WindowServer assigned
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

/// What a finished stand-in presentation owes the screen.
///
/// A stand-in may only be withdrawn (`Hide`) when every fact says the real
/// window can be shown at the target. Any "no", and any unreadable fact, keeps
/// the cover up (`KeepShown`): a desktop hole is worse than a stale cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInLanding {
    /// The real window is visibly at the target; take the proxy off screen.
    Hide,
    /// The real window cannot be shown there (or that cannot be proven);
    /// keep the proxy on screen.
    KeepShown,
}

/// Whether the layout pass's write landed.
///
/// Mirrors the three outcomes of the layout report that matter to the landing
/// decision. Anything else (a skipped or unreadable pass) counts as a
/// refusal: it is not evidence that the real window moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInWrite {
    /// The write request returned success. The live frame still has to agree.
    Written,
    /// The write failed, or this pass issued none.
    Rejected,
    /// The application kept answering the same different frame.
    ApplicationClamped,
}

/// The controls to draw, in left-to-right order, with their per-button
/// enabled state. A control whose attribute is missing is absent from the
/// list, so the remaining buttons stay left-aligned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlState {
    pub control: StandInControl,
    pub enabled: bool,
}

/// What the platform should draw inside one stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInControlsPresentation {
    pub controls: Vec<StandInControlState>,
    /// The single control under the pointer, which shows its glyph.
    pub hovered: Option<StandInControl>,
    /// The control currently held down.
    pub pressed: Option<StandInControl>,
    /// Whether the stand-in represents the focused window. Only a focused
    /// stand-in draws the three traffic-light colours; a stand-in shown merely
    /// because the pointer is over it draws the inactive grey.
    pub focused: bool,
}

impl StandInControlsPresentation {
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }

    /// Whether the cluster draws its glyphs.
    ///
    /// The system asks the button group, not each button: the pointer anywhere
    /// on the cluster (any one button's hit rect) reveals `×`, `−`, and `+`
    /// together, and leaving every button hides all three. One judgement drives
    /// all three buttons.
    pub fn glyphs_visible(&self) -> bool {
        self.hovered.is_some()
    }
}

/// Read-only snapshot of one currently presented stand-in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresentedStandIn {
    pub logical: LogicalWindowId,
    pub rect: Rect,
    pub platform_window: Option<slat_core::WindowId>,
    pub snapshot_target: Option<SnapshotTarget>,
}
