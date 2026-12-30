//! The shared reveal timing primitive (`.scratch/overlay-reveal/spec.md` Q6).
//!
//! Both Overlay members reveal with no enter delay and hide after a
//! configurable exit lag, so the debounce timing lives in exactly one place.
//! The state machine is pure: the caller feeds pointer membership and injected
//! event times, and reads [`RevealTiming::presents`] to decide presentation.

use std::time::{Duration, Instant};

/// The three timing phases of a reveal. Unlike the historical Slot machine
/// there is no `Entering` phase: the enter delay is `0ms`, so an inside
/// verdict presents on the same event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RevealPhase {
    #[default]
    Hidden,
    Visible,
    Exiting,
}

/// One member's reveal debounce: `0ms` enter, `exit`-long leave lag.
#[derive(Debug, Clone, Copy)]
pub(super) struct RevealTiming {
    exit: Duration,
    phase: RevealPhase,
    deadline: Option<Instant>,
}

impl RevealTiming {
    pub(super) const fn new(exit: Duration) -> Self {
        Self {
            exit,
            phase: RevealPhase::Hidden,
            deadline: None,
        }
    }

    /// Whether the member should currently present. `Exiting` still presents:
    /// the hide is debounced, not instant.
    pub(super) const fn presents(&self) -> bool {
        matches!(self.phase, RevealPhase::Visible | RevealPhase::Exiting)
    }

    /// Feed a pointer-membership verdict. Entering presents immediately;
    /// leaving starts the exit clock; re-entering inside that window cancels
    /// the hide instead of restarting any transition. Returns whether the
    /// presented verdict flipped.
    pub(super) fn pointer_moved(&mut self, inside: bool, now: Instant) -> bool {
        let before = self.presents();
        match (self.phase, inside) {
            (RevealPhase::Hidden, true) => {
                self.phase = RevealPhase::Visible;
                self.deadline = None;
            }
            (RevealPhase::Visible, false) => {
                self.phase = RevealPhase::Exiting;
                self.deadline = Some(now + self.exit);
            }
            (RevealPhase::Exiting, true) => {
                self.phase = RevealPhase::Visible;
                self.deadline = None;
            }
            // Leaving an exiting member keeps the running deadline: re-arming
            // it on every tick would starve the hide instead of finishing it.
            (RevealPhase::Exiting, false) => {}
            (RevealPhase::Hidden, false) => {}
            // Already presenting, still inside: nothing to change.
            (RevealPhase::Visible, true) => {}
        }
        self.presents() != before
    }

    /// Whether an exit deadline is currently armed (still waiting to flip).
    pub(super) const fn has_active_timer(&self) -> bool {
        self.deadline.is_some()
    }

    /// The instant this member's running exit deadline expires.
    pub(super) const fn next_deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Advance the running deadline to `now`. Returns whether the member
    /// stopped presenting.
    pub(super) fn advance(&mut self, now: Instant) -> bool {
        let Some(deadline) = self.deadline else {
            return false;
        };
        if now < deadline {
            return false;
        }
        let was_presenting = self.presents();
        self.phase = RevealPhase::Hidden;
        self.deadline = None;
        was_presenting
    }

    /// Drop the member to hidden immediately. Returns whether it was
    /// presenting before. Used by context resets and the fail-closed path: a
    /// hide nobody could predict must not wait out the exit lag.
    pub(super) fn reset(&mut self) -> bool {
        let was_presenting = self.presents();
        self.phase = RevealPhase::Hidden;
        self.deadline = None;
        was_presenting
    }
}
