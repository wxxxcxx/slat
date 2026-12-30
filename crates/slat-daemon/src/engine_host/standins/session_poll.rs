use super::*;

use std::time::Duration;

/// The session-window poll's cadence (ADR-0011): one second. It is not the
/// discovery path for applications the daemon observes — their
/// `AXWindowCreated` attaches in the launch/activation batch. It only bounds
/// how long an unobserved or failed-to-observe application can go unnoticed.
const SESSION_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// The session-window poll's memo: the last poll time and the last observed
/// `(window, on-screen)` set. The poll itself — the desktop read and the
/// side effects of a detected change — stays with the caller; this only owns
/// the cadence and the change detection.
#[derive(Debug, Default)]
pub(in crate::engine_host) struct SessionPoll {
    last: Option<Instant>,
    observed: Option<BTreeSet<(WindowId, bool)>>,
}

impl SessionPoll {
    /// Whether a poll is due at `now`.
    pub(in crate::engine_host) fn is_due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|last| now.duration_since(last) >= SESSION_POLL_INTERVAL)
    }

    /// The next instant a poll is due. Never polled means due now.
    pub(in crate::engine_host) fn next_deadline(&self, now: Instant) -> Instant {
        self.last.map_or(now, |last| last + SESSION_POLL_INTERVAL)
    }

    /// Record that a poll ran at `now`.
    pub(in crate::engine_host) fn note_polled(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// Compare a freshly read snapshot against the last observed set.
    /// Records the snapshot and reports whether it differs from the previous
    /// one — the caller reacts to a change, not to a poll.
    pub(in crate::engine_host) fn observe(&mut self, snapshot: BTreeSet<(WindowId, bool)>) -> bool {
        if self.observed.as_ref() == Some(&snapshot) {
            return false;
        }
        self.observed = Some(snapshot);
        true
    }
}
