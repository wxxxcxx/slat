use spool_domain::{SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY};
use std::time::Instant;

/// The reveal state machine's states. `Entering` and `Exiting` are the debounced
/// waiting halves: the handle presents only in `Visible` and `Exiting` (the exit
/// lags the reveal, so leaving never snaps the handle away mid-crossing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RevealState {
    #[default]
    Hidden,
    Entering,
    Visible,
    Exiting,
}

/// Pure reveal state machine for one Slot Drag Handle. The caller computes
/// pointer membership against the current visible difference and feeds it as
/// events; every method takes the event time, so tests drive the clock.
#[derive(Debug, Default)]
pub(crate) struct HandleRevealMachine {
    state: RevealState,
    deadline: Option<Instant>,
}

impl HandleRevealMachine {
    /// The current state, for the state-machine tests.
    #[cfg(test)]
    pub(crate) const fn state(&self) -> RevealState {
        self.state
    }

    /// Whether the carrier should currently present the handle. `Exiting`
    /// still presents: the hide is debounced, not instant.
    pub(crate) const fn presents(&self) -> bool {
        matches!(self.state, RevealState::Visible | RevealState::Exiting)
    }

    /// The pointer crossed the visible region's boundary (or the region was
    /// recomputed under a stationary pointer). Edge jitter inside the same
    /// state keeps the running deadline instead of re-arming it, so a pointer
    /// dithering across the boundary cannot starve the reveal.
    pub(crate) fn pointer_moved(&mut self, inside: bool, now: Instant) {
        match (self.state, inside) {
            (RevealState::Hidden, true) => {
                self.state = RevealState::Entering;
                self.deadline = Some(now + SLOT_DRAG_HANDLE_ENTER_DELAY);
            }
            // A pass-through gesture never reveals, so there is nothing to
            // hide: dropping straight back to Hidden is what keeps a quick
            // crossing from flickering.
            (RevealState::Entering, false) => {
                self.state = RevealState::Hidden;
                self.deadline = None;
            }
            (RevealState::Visible, false) => {
                self.state = RevealState::Exiting;
                self.deadline = Some(now + SLOT_DRAG_HANDLE_EXIT_DELAY);
            }
            // The exit lag exists exactly for this: crossing back inside the
            // exit window cancels the hide instead of re-running the enter
            // delay, so the handle never flickers on a quick exit-and-return.
            (RevealState::Exiting, true) => {
                self.state = RevealState::Visible;
                self.deadline = None;
            }
            _ => {}
        }
    }

    /// Advance the running deadline to `now`. Presentation changes here are
    /// what the tick driver re-presents on.
    pub(crate) fn advance(&mut self, now: Instant) {
        let Some(deadline) = self.deadline else {
            return;
        };
        if now < deadline {
            return;
        }
        match self.state {
            RevealState::Entering => self.state = RevealState::Visible,
            RevealState::Exiting => self.state = RevealState::Hidden,
            _ => {}
        }
        self.deadline = None;
    }

    /// Space switches, pause, tiling-off and a vanished placement reset the
    /// hover context: hover is a pointer fact about one placement, never
    /// carried across contexts.
    pub(crate) fn reset(&mut self) {
        self.state = RevealState::Hidden;
        self.deadline = None;
    }
}
