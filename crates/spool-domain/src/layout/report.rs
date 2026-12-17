use super::FrameTransition;
use crate::{LogicalWindowId, Rect};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutWindowReason {
    AlreadyAtTarget,
    InitialTarget,
    TargetChanged,
    GeometryMismatch,
    WriteRefused,
    WindowUnavailable,
    MaximizeWindowPassedThrough,
    /// The same target and the same live frame have survived the bounded
    /// retry: the application is clamping or quantizing the write, so the
    /// window is left where it is until either side changes.
    ApplicationClamped,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayoutWindowStatus {
    Skipped(LayoutWindowReason),
    Written(LayoutWindowReason),
    Rejected {
        reason: LayoutWindowReason,
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutWindowReport {
    pub window_id: LogicalWindowId,
    pub transition: FrameTransition,
    pub status: LayoutWindowStatus,
}

/// One covered target whose visible face is its cover for this transition
/// (Item #167): the stand-in flies from `from` to `to` on the engine's frame
/// timeline while the real window stays parked behind it, and the timeline's
/// endpoint hands the identity over (dismiss the cover, show the real window
/// on `to`). The caller starts the cover's timeline and owns the endpoint.
///
/// On a Maximize exit the endpoint may instead keep the cover: when the
/// restored frame cannot hold the real window the flight is cover-only, the
/// real window stays parked and the cover becomes the resident proxy
/// (`lands_real_window == false`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInCoverFlight {
    pub window_id: LogicalWindowId,
    /// The cover's live frame — the transition's visible origin.
    pub from: Rect,
    /// Where the cover ends; the real window lands there too when
    /// `lands_real_window`.
    pub to: Rect,
    /// Whether the timeline's endpoint switches identity to the real window
    /// (`true`) or leaves the cover up as the resident Snapshot Proxy
    /// (`false`, the target cannot hold the real window).
    pub lands_real_window: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutPassReport {
    pub layouts: HashMap<crate::NodeId, Rect>,
    /// Per-window target/current-frame comparison. Skipped windows remain in
    /// this projection so callers can inspect the complete diff.
    pub window_results: Vec<LayoutWindowReport>,
    pub writes: usize,
    pub skipped: usize,
    pub errors: usize,
    /// Windows whose write request was attempted, including refusals.
    pub written_windows: Vec<LogicalWindowId>,
    /// Windows whose write request returned success. This does not read the
    /// frame back; rejected requests must never seed layout echo suppression.
    pub accepted_windows: Vec<LogicalWindowId>,
    /// Real windows whose frame write succeeded while a stand-in still covered
    /// them. The caller dismisses these covers on the next layout pass, after
    /// the real window has had one frame to accept the new geometry.
    pub standin_dismissals: Vec<LogicalWindowId>,
    /// Covered targets whose visible motion belongs to the cover, not to the
    /// real window behind it (Item #167). The real window is written on the
    /// cover's timeline endpoint, when the cover already occupies `to`.
    pub standin_cover_flights: Vec<StandInCoverFlight>,
    /// Neighbour placements an animated Maximize exit deferred until the
    /// target's cover flight lands (Item #196). The caller restores them after
    /// the target's endpoint so no neighbour reappears before the cover flies.
    pub deferred_exit_siblings: Vec<LogicalWindowId>,
    /// Windows whose live facts could not be read in this pass. Unlike a
    /// window that was read and found absent, these were never evaluated: the
    /// pass skipped their write. The caller must schedule a retry; the retry
    /// goes through the same snapshot pipeline, whose readiness gate decides
    /// when the facts can be read again. Presence here is not a user-visible
    /// failure; it is a deferred write.
    pub unreadable_windows: Vec<LogicalWindowId>,
    /// Windows this pass deliberately left alone because the application
    /// answered the same target with the same different frame for
    /// [`CLAMPED_RETRY_LIMIT`] consecutive passes. Unlike a read failure,
    /// their facts were read and the engine chose not to keep rewriting a
    /// write the application rejects. Not a user-visible failure either: the
    /// next target change, new geometry fact, or Manual Reconcile retries.
    pub clamped_windows: Vec<LogicalWindowId>,
}
