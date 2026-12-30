//! Tick-driven frame timeline state machine.
//!
//! Holds one active frame flight per [`PlatformWindow`]: a start frame, a
//! target frame, and the injected start time. Every advance takes `now` as a
//! parameter and returns declarative [`TimelineFrame`] steps the engine turns
//! into `place(Moving, frame)` / `place(Arrived, frame)` requests. No clock is
//! read here; identical input sequences and time steps produce identical
//! output.

use crate::animation::{ease_out_cubic, interpolate_frame};
use slat_core::Rect;
use slat_platform_api::PlatformWindow;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Animation timeline parameters passed into the engine at construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTimelineSpec {
    pub duration: Duration,
}

impl FrameTimelineSpec {
    /// Instant placement: every desired target lands in one tick.
    pub const INSTANT: Self = Self {
        duration: Duration::ZERO,
    };
}

impl Default for FrameTimelineSpec {
    fn default() -> Self {
        Self::INSTANT
    }
}

/// One declarative step emitted by [`FrameTimeline::advance`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineFrame {
    /// An intermediate frame for an in-flight transition.
    Moving { window: PlatformWindow, frame: Rect },
    /// The exact endpoint frame; the flight is finished.
    Arrived { window: PlatformWindow, frame: Rect },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Flight {
    from: Rect,
    to: Rect,
    started_at: Instant,
}

/// Per-window frame interpolation timeline.
#[derive(Debug, Clone, Default)]
pub struct FrameTimeline {
    spec: FrameTimelineSpec,
    flights: BTreeMap<PlatformWindow, Flight>,
}

impl FrameTimeline {
    pub fn new(spec: FrameTimelineSpec) -> Self {
        Self {
            spec,
            flights: BTreeMap::new(),
        }
    }

    pub fn spec(&self) -> FrameTimelineSpec {
        self.spec
    }

    pub fn is_empty(&self) -> bool {
        self.flights.is_empty()
    }

    pub fn is_active(&self, window: PlatformWindow) -> bool {
        self.flights.contains_key(&window)
    }

    pub fn active_windows(&self) -> Vec<PlatformWindow> {
        self.flights.keys().copied().collect()
    }

    pub fn target(&self, window: PlatformWindow) -> Option<Rect> {
        self.flights.get(&window).map(|flight| flight.to)
    }

    /// The frame the window should visually be at `now` for its active flight,
    /// or `None` when no flight owns it.
    pub fn frame_at(&self, window: PlatformWindow, now: Instant) -> Option<Rect> {
        self.flights
            .get(&window)
            .map(|flight| self.sample(flight, now))
    }

    /// Start or retarget a flight from `from` to `to` at `now`. A retarget
    /// keeps the visible progress: the new segment starts at the frame the
    /// old flight currently shows.
    pub fn begin(&mut self, window: PlatformWindow, from: Rect, to: Rect, now: Instant) {
        let start = self
            .flights
            .get(&window)
            .map_or(from, |existing| self.sample(existing, now));
        self.flights.insert(
            window,
            Flight {
                from: start,
                to,
                started_at: now,
            },
        );
    }

    pub fn forget(&mut self, window: PlatformWindow) -> bool {
        self.flights.remove(&window).is_some()
    }

    pub fn clear(&mut self) {
        self.flights.clear();
    }

    /// Advance every flight at `now` and emit its frame steps deterministically
    /// in handle order. Flights reaching their duration emit `Arrived` and are
    /// removed.
    pub fn advance(&mut self, now: Instant) -> Vec<TimelineFrame> {
        let mut steps = Vec::with_capacity(self.flights.len());
        let mut finished = Vec::new();
        for (&window, flight) in &self.flights {
            if now.saturating_duration_since(flight.started_at) >= self.spec.duration {
                steps.push(TimelineFrame::Arrived {
                    window,
                    frame: flight.to,
                });
                finished.push(window);
            } else {
                steps.push(TimelineFrame::Moving {
                    window,
                    frame: self.sample(flight, now),
                });
            }
        }
        for window in finished {
            self.flights.remove(&window);
        }
        steps
    }

    /// Earliest instant at which any active flight reaches its target.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.flights
            .values()
            .map(|flight| flight.started_at + self.spec.duration)
            .min()
    }

    fn sample(&self, flight: &Flight, now: Instant) -> Rect {
        let elapsed = now.saturating_duration_since(flight.started_at);
        let progress = if self.spec.duration.is_zero() {
            1.0
        } else {
            (elapsed.as_secs_f64() / self.spec.duration.as_secs_f64()).clamp(0.0, 1.0)
        };
        interpolate_frame(flight.from, flight.to, ease_out_cubic(progress))
    }
}
