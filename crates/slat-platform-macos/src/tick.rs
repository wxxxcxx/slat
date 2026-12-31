//! Implementation-package tick hub.
//!
//! The daemon owns exactly one tick scheduler; the implementation package may
//! not schedule its own timers or read its own clock. Every time-driven state
//! machine inside the package registers here and is advanced from
//! `Platform::advance(now)` with the single tick's `now`, reporting the
//! instant it next needs work through `Platform::next_deadline()`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The loop-Hz frame interval used by continuous animations when the
/// composition root has not injected a configured cadence yet.
pub(crate) const DEFAULT_FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// One implementation-owned time state machine.
///
/// `advance` runs with the daemon-injected clock. `next_deadline` reports the
/// earliest instant the machine needs the next tick; it never reads a clock
/// itself, so a state change that needs immediate work returns the last
/// injected `now` (which the scheduler treats as "wake now").
pub(crate) trait TickTarget {
    fn advance(&mut self, now: Instant);
    /// `frame` is the configured loop-Hz frame interval for continuous
    /// animation deadlines.
    fn next_deadline(&self, frame: Duration) -> Option<Instant>;
}

/// Shared handle every implementation subsystem holds to the one tick hub.
#[derive(Clone, Default)]
pub struct MacosTickHub {
    targets: Rc<RefCell<Vec<Rc<RefCell<dyn TickTarget>>>>>,
    last_now: Rc<RefCell<Option<Instant>>>,
    frame_interval: Rc<Cell<Duration>>,
}

impl MacosTickHub {
    pub fn new() -> Self {
        Self {
            targets: Rc::new(RefCell::new(Vec::new())),
            last_now: Rc::new(RefCell::new(None)),
            frame_interval: Rc::new(Cell::new(DEFAULT_FRAME_INTERVAL)),
        }
    }

    /// Set the loop-Hz frame cadence continuous implementation animations
    /// request through `next_deadline`.
    pub fn set_frame_interval(&self, frame: Duration) {
        if !frame.is_zero() {
            self.frame_interval.set(frame);
        }
    }

    pub(crate) fn register(&self, target: Rc<RefCell<dyn TickTarget>>) {
        self.targets.borrow_mut().push(target);
    }

    pub(crate) fn advance(&self, now: Instant) {
        *self.last_now.borrow_mut() = Some(now);
        let targets: Vec<Rc<RefCell<dyn TickTarget>>> = self.targets.borrow().clone();
        for target in targets {
            target.borrow_mut().advance(now);
        }
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        let frame = self.frame_interval.get();
        self.targets
            .borrow()
            .iter()
            .filter_map(|target| target.borrow().next_deadline(frame))
            .min()
    }

    /// The `now` of the latest `advance`, used to turn "needs work now" into
    /// an absolute deadline without reading a clock.
    pub(crate) fn last_now(&self) -> Option<Instant> {
        *self.last_now.borrow()
    }
}
