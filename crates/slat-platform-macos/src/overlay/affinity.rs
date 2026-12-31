use crate::skylight;
use slat_platform_api::legacy::{DisplayAndSpaceReading, DisplayInfo, SpaceId, WindowId};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// A per-Space window's Space affinity is fixed by the Space that is frontmost
/// the first time it orders in; ordering the same window in again never
/// rebinds it (ADR-0024). This state machine makes that moment deliberate:
///
/// * a window orders in only while its own Space is positively visible;
/// * a window the WindowServer reports on another Space is hidden and rebuilt,
///   never reused;
/// * a Space that disappears and reappears starts a fresh binding round.
#[derive(Debug, Default)]
pub(crate) struct SpaceAffinity {
    ordered_in: bool,
    ordered_at: Option<Instant>,
    awaiting_check: bool,
    last_check: Option<Instant>,
    last_visible: Option<bool>,
    consecutive_failures: u32,
    abandoned: bool,
    abandoned_at: Option<Instant>,
}

/// Enough time for the WindowServer to commit an order-in before its Space
/// membership is read back.
const AFFINITY_SETTLE: Duration = Duration::from_millis(250);
/// A second read is attempted at most this often after an unreadable one.
const AFFINITY_RETRY: Duration = Duration::from_millis(500);
/// Consecutive misbound rebuilds before a surface stays hidden.
const MAX_AFFINITY_FAILURES: u32 = 3;
/// An abandoned surface gets one new binding attempt this often, so a Space
/// whose visibility flip was never observed still heals.
const AFFINITY_ABANDON_RETRY: Duration = Duration::from_secs(10);

/// What a deferred affinity read concluded for one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AffinityVerdict {
    /// The WindowServer confirms the window sits on its target Space.
    Bound,
    /// The window is on another Space: destroy it and present it again.
    Misbound,
    /// Too many rebuilds; leave the surface hidden until the Space flips or
    /// the abandon retry interval elapses.
    Abandoned,
}

impl SpaceAffinity {
    pub(crate) const fn is_abandoned(&self) -> bool {
        self.abandoned
    }

    /// Record the target Space's current visibility. A hidden→visible flip
    /// starts a fresh binding round for an abandoned surface immediately.
    pub(crate) fn observe(&mut self, visible: Option<bool>) {
        let Some(visible) = visible else {
            return;
        };
        if visible && self.last_visible == Some(false) {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
        }
        self.last_visible = Some(visible);
    }

    /// Earliest instant this state machine needs a tick to check/retry.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        if self.abandoned {
            return self.abandoned_at.map(|at| at + AFFINITY_ABANDON_RETRY);
        }
        if !self.awaiting_check || !self.ordered_in {
            return None;
        }
        let ordered_at = self.ordered_at?;
        Some(match self.last_check {
            Some(last) => last + AFFINITY_RETRY,
            None => ordered_at + AFFINITY_SETTLE,
        })
    }

    /// An abandoned surface may make one new binding attempt.
    pub(crate) fn abandon_retry_due(&self, now: Instant) -> bool {
        self.abandoned
            && self
                .abandoned_at
                .is_some_and(|at| now.saturating_duration_since(at) >= AFFINITY_ABANDON_RETRY)
    }

    /// The window may order in now: its own Space is visible, it is not
    /// ordered in yet, and no earlier binding round was abandoned (or the
    /// retry interval has elapsed).
    pub(crate) fn may_order_in(&self, visible: Option<bool>, now: Instant) -> bool {
        matches!(visible, Some(true))
            && !self.ordered_in
            && (!self.abandoned || self.abandon_retry_due(now))
    }

    /// The window must leave the screen: its own Space is not visible.
    pub(crate) fn must_order_out(&self, visible: Option<bool>) -> bool {
        matches!(visible, Some(false)) && self.ordered_in
    }

    pub(crate) fn mark_ordered_in(&mut self, now: Instant) {
        self.ordered_in = true;
        self.ordered_at = Some(now);
        self.awaiting_check = true;
        self.last_check = None;
    }

    pub(crate) fn mark_ordered_out(&mut self) {
        self.ordered_in = false;
        self.ordered_at = None;
        self.awaiting_check = false;
        self.last_check = None;
    }

    /// A deferred read of the window's actual Space membership is due.
    pub(crate) fn should_check(&mut self, now: Instant) -> bool {
        if !self.awaiting_check || !self.ordered_in {
            return false;
        }
        let Some(ordered_at) = self.ordered_at else {
            return false;
        };
        if now.saturating_duration_since(ordered_at) < AFFINITY_SETTLE {
            return false;
        }
        if self
            .last_check
            .is_some_and(|last| now.saturating_duration_since(last) < AFFINITY_RETRY)
        {
            return false;
        }
        self.last_check = Some(now);
        true
    }

    pub(crate) fn resolve(&mut self, bound: bool, now: Instant) -> AffinityVerdict {
        self.awaiting_check = false;
        if bound {
            self.consecutive_failures = 0;
            self.abandoned = false;
            self.abandoned_at = None;
            return AffinityVerdict::Bound;
        }
        self.consecutive_failures += 1;
        if self.consecutive_failures >= MAX_AFFINITY_FAILURES {
            self.abandoned = true;
            self.abandoned_at = Some(now);
            return AffinityVerdict::Abandoned;
        }
        AffinityVerdict::Misbound
    }
}

/// The Spaces some display currently shows. `None` means the inventory could
/// not be read: callers may keep existing windows but must never create a new
/// Space binding from it.
pub(crate) fn visible_spaces() -> Option<BTreeSet<SpaceId>> {
    crate::system_desktop::SystemDesktop::new()
        .displays()
        .ok()
        .as_deref()
        .and_then(visible_space_set)
}

/// An inventory in which no display reports a current Space is unreadable, not
/// "every Space is hidden": the SkyLight half can fail while AppKit's screen
/// inventory still succeeds.
pub(crate) fn visible_space_set(displays: &[DisplayInfo]) -> Option<BTreeSet<SpaceId>> {
    let spaces: BTreeSet<SpaceId> = displays
        .iter()
        .filter_map(|display| display.current_space)
        .collect();
    (!spaces.is_empty()).then_some(spaces)
}

/// The Spaces the WindowServer reports for one Slat-owned window. `None` when
/// the read failed or reported nothing, so callers never rebuild on doubt.
pub(crate) fn window_spaces(window_number: isize) -> Option<Vec<SpaceId>> {
    let number = u32::try_from(window_number)
        .ok()
        .filter(|number| *number > 0)?;
    skylight::spaces_for_window(WindowId(number))
        .ok()
        .filter(|spaces| !spaces.is_empty())
}
