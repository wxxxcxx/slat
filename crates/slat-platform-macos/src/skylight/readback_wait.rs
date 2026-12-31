//! Pure deadline-driven readback state machine for Space lifecycle mutations.
//!
//! The adapter supplies the tick's `now` and one read closure; no clock or
//! sleep lives here. A synchronous compatibility port may pump the run loop
//! between `Pending` turns, while the state machine itself is fake-time
//! testable and bounded by an explicit deadline.

use std::time::{Duration, Instant};

pub(super) enum WaitOutcome<T> {
    Ready(T),
    Pending,
    TimedOut,
}

pub(super) struct ReadbackWait<'a, T> {
    deadline: Instant,
    read: Box<dyn FnMut() -> Option<T> + 'a>,
}

impl<'a, T> ReadbackWait<'a, T> {
    pub(super) fn new(
        now: Instant,
        budget: Duration,
        read: impl FnMut() -> Option<T> + 'a,
    ) -> Self {
        Self {
            deadline: now + budget,
            read: Box::new(read),
        }
    }

    pub(super) fn poll(&mut self, now: Instant) -> WaitOutcome<T> {
        if let Some(value) = (self.read)() {
            return WaitOutcome::Ready(value);
        }
        if now >= self.deadline {
            return WaitOutcome::TimedOut;
        }
        WaitOutcome::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn readback_wait_is_pure_and_fake_time_bounded() {
        let start = Instant::now();
        let budget = Duration::from_secs(3);
        let attempts = Rc::new(Cell::new(0_u32));
        let counter = Rc::clone(&attempts);
        let mut wait = ReadbackWait::new(start, budget, move || {
            counter.set(counter.get() + 1);
            (counter.get() >= 2).then_some(42_u32)
        });
        assert!(matches!(wait.poll(start), WaitOutcome::Pending));
        assert!(matches!(
            wait.poll(start + Duration::from_millis(50)),
            WaitOutcome::Ready(42)
        ));
        assert_eq!(attempts.get(), 2);

        let mut never = ReadbackWait::new(start, budget, || None::<()>);
        assert!(matches!(never.poll(start), WaitOutcome::Pending));
        assert!(matches!(never.poll(start + budget), WaitOutcome::TimedOut));
    }
}
