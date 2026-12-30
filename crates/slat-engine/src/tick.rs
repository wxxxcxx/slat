//! Single tick scheduler math: the daemon wakes at the earliest of the
//! engine/platform/host deadlines, the loop-Hz frame cadence while dirty, and
//! the idle fallback. No clock is read here; the caller injects `now`.

use std::time::{Duration, Instant};

/// How long a converged, quiet daemon sleeps before its fallback tick.
pub const IDLE_FALLBACK_INTERVAL: Duration = Duration::from_millis(200);

/// Everything the single tick scheduler compares for one wake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickInputs {
    pub now: Instant,
    pub engine_deadline: Option<Instant>,
    pub platform_deadline: Option<Instant>,
    pub host_deadline: Option<Instant>,
    /// The loop-Hz frame deadline while the host is dirty, already resolved
    /// against the previous frame deadline by [`next_loop_deadline`].
    pub dirty_frame_deadline: Option<Instant>,
}

/// The next wake of the single tick scheduler.
pub fn next_tick_deadline(input: TickInputs) -> Instant {
    let idle = input.now + IDLE_FALLBACK_INTERVAL;
    [
        input.engine_deadline,
        input.platform_deadline,
        input.host_deadline,
        input.dirty_frame_deadline,
    ]
    .into_iter()
    .flatten()
    .fold(idle, Instant::min)
}

/// Keep the loop-Hz frame grid without accumulating a catch-up backlog: a
/// loop that finished before its next grid point waits for that point, while
/// an overrun starts the next frame immediately.
pub fn next_loop_deadline(
    previous_deadline: Instant,
    finished_at: Instant,
    interval: Duration,
) -> Instant {
    (previous_deadline + interval).max(finished_at)
}
