#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Platform-independent convergence engine: per-tick derived desired state,
//! convergence ledger, write settlement, animation timeline and interpolation,
//! and reconcile scheduling values.

#![forbid(unsafe_code)]

mod animation;
mod engine;
mod ledger;
mod observation;
mod reconcile;
mod tick;
mod timeline;
mod write_settlement;

#[cfg(test)]
mod tests;

use slat_core::{DisplayId, Point, ProcessId, Rect, Size, SpaceId};
use slat_platform_api::{PlaceKind, PlatformWindow, Reach, WriteAxes};

pub use animation::{
    STANDIN_FLIGHT_EASING_CONTROL_POINTS, ease_out_cubic, ease_standin_flight, interpolate_frame,
    interpolate_opacity,
};
pub use engine::{ConvergenceReport, Engine, EngineConfig, ObservationReport, WakeReason};
pub use ledger::{
    DesiredDiff, DesiredEntry, DesiredStateLedger, LedgerWindowKind, ShadowDiffStats,
};
pub use observation::ObservationDirtyReason;
pub use reconcile::{
    DirtyMark, DirtyReason, ManualReconcileOutcome, PassOrigin, ReconcileGate, ReconcileScheduler,
};
pub use tick::{IDLE_FALLBACK_INTERVAL, TickInputs, next_loop_deadline, next_tick_deadline};
pub use timeline::{
    FrameTimeline, FrameTimelineSpec, InterruptedFlight, OpacityFade, TimelineFrame, TimelineSample,
};
pub use write_settlement::{
    DEFAULT_MAX_SETTLE_ROUNDS, PendingWrite, WriteOutcome, WriteSettlement,
    WriteSettlementConfirmer,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesiredState {
    pub windows: Vec<DesiredWindow>,
    pub focus: Option<PlatformWindow>,
    pub intents: Vec<WindowIntent>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesiredWindow {
    pub id: PlatformWindow,
    pub frame: Rect,
    pub visibility: DesiredVisibility,
    pub kind: DesiredWindowKind,
    pub constrain: bool,
    pub fullscreen: Option<bool>,
    pub desktop: Option<DesktopTarget>,
    /// The write contract the next placement of this window carries.
    pub write: DesiredWrite,
    /// Ordered prelude writes captured before `frame` landed (for example
    /// the park arm of an unpark sequence). Empty when one placement is
    /// enough; when present the engine issues them in order before the
    /// final placement.
    pub write_legs: Vec<DesiredWriteLeg>,
}

/// The write-intent fields one desired placement carries to the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesiredWrite {
    pub kind: PlaceKind,
    pub axes: WriteAxes,
    pub reach: Reach,
    pub interactive: bool,
    pub pid: Option<ProcessId>,
}

impl Default for DesiredWrite {
    fn default() -> Self {
        Self {
            kind: PlaceKind::Place,
            axes: WriteAxes::Full,
            reach: Reach::Visible,
            interactive: false,
            pid: None,
        }
    }
}

/// One ordered write of a multi-leg sequence captured for a window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesiredWriteLeg {
    pub frame: Rect,
    pub constrain: bool,
    pub write: DesiredWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesiredVisibility {
    Shown,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesiredWindowKind {
    Tiled,
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopTarget {
    Space(SpaceId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowIntent {
    Raise(PlatformWindow),
    Minimize(PlatformWindow),
    Fullscreen {
        id: PlatformWindow,
        enter: bool,
    },
    Close(PlatformWindow),
    QuitApp(ProcessId),
    SwitchSpace {
        display: DisplayId,
        target: SpaceId,
    },
    MoveToSpace {
        id: PlatformWindow,
        space: SpaceId,
    },
    CreateSpace {
        display: DisplayId,
    },
    DestroySpace {
        display: DisplayId,
        space: SpaceId,
        index: usize,
    },
    MoveSpace {
        display: DisplayId,
        space: SpaceId,
        target_index: usize,
    },
    WarpPointer(Point),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SizeTolerance {
    pub value: Size,
}
