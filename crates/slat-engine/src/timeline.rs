//! Tick-driven stand-in frame timeline state machine.
//!
//! Holds one active frame flight per [`PlatformWindow`]: a start frame, a
//! target frame, the fade paired with the flight (if any), and the injected
//! start time. Every advance takes `now` as a parameter and returns
//! declarative [`TimelineFrame`] steps the engine turns into
//! `place(Moving, frame)` / `place(Arrived, frame)` requests. No clock is read
//! here; identical input sequences and time steps produce identical output.

use crate::animation::{ease_standin_flight, interpolate_frame, interpolate_opacity};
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

/// An opacity fade synchronized with one flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpacityFade {
    pub from: f64,
    pub to: f64,
}

/// One sampled point of an active flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineSample {
    pub frame: Rect,
    pub opacity: Option<f64>,
}

/// The stopped state of an interrupted flight, ready to be resumed from the
/// frame and opacity it was showing when it stopped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InterruptedFlight {
    pub window: PlatformWindow,
    pub frame: Rect,
    pub target: Rect,
    /// Remaining fade from the interrupted opacity to the fade's original end.
    pub opacity: Option<OpacityFade>,
}

/// One declarative step emitted by [`FrameTimeline::advance`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineFrame {
    /// An intermediate frame for an in-flight transition.
    Moving {
        window: PlatformWindow,
        frame: Rect,
        opacity: Option<f64>,
    },
    /// The exact endpoint frame; the flight is finished.
    Arrived {
        window: PlatformWindow,
        frame: Rect,
        opacity: Option<f64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Flight {
    from: Rect,
    to: Rect,
    started_at: Instant,
    opacity: Option<OpacityFade>,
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
        self.sample_at(window, now).map(|sample| sample.frame)
    }

    /// The frame and opacity the window shows at `now`, or `None` when no
    /// flight owns it.
    pub fn sample_at(&self, window: PlatformWindow, now: Instant) -> Option<TimelineSample> {
        self.flights
            .get(&window)
            .map(|flight| self.sample(flight, now))
    }

    /// Start or retarget a flight from `from` to `to` at `now`. A retarget
    /// keeps the visible progress: the new segment starts at the frame the
    /// old flight currently shows and carries any paired fade forward. A
    /// repeated identical target is a no-op and never restarts the flight.
    pub fn begin(&mut self, window: PlatformWindow, from: Rect, to: Rect, now: Instant) {
        if let Some(existing) = self.flights.get(&window)
            && existing.to == to
        {
            return;
        }
        self.begin_locked(window, from, to, None, false, now);
    }

    /// Start or retarget a flight with an optional synchronized opacity fade.
    /// A repeated identical target and fade is a no-op.
    pub fn begin_with_opacity(
        &mut self,
        window: PlatformWindow,
        from: Rect,
        to: Rect,
        opacity: Option<OpacityFade>,
        now: Instant,
    ) {
        let opacity = normalize_opacity(opacity);
        if let Some(existing) = self.flights.get(&window)
            && existing.to == to
            && existing.opacity == opacity
        {
            return;
        }
        self.begin_locked(window, from, to, opacity, true, now);
    }

    fn begin_locked(
        &mut self,
        window: PlatformWindow,
        from: Rect,
        to: Rect,
        opacity: Option<OpacityFade>,
        replace_opacity: bool,
        now: Instant,
    ) {
        if let Some(existing) = self.flights.get(&window) {
            let current = self.sample(existing, now);
            let carried = normalize_opacity(existing.opacity.map(|fade| OpacityFade {
                from: current.opacity.unwrap_or(fade.to),
                to: fade.to,
            }));
            self.flights.insert(
                window,
                Flight {
                    from: current.frame,
                    to,
                    started_at: now,
                    opacity: if replace_opacity { opacity } else { carried },
                },
            );
            return;
        }
        self.flights.insert(
            window,
            Flight {
                from,
                to,
                started_at: now,
                opacity,
            },
        );
    }

    /// Stop one flight at its current visible sample. The caller may hand the
    /// returned state to [`Self::resume`] to keep flying from where it stopped.
    pub fn interrupt(&mut self, window: PlatformWindow, now: Instant) -> Option<InterruptedFlight> {
        let flight = self.flights.remove(&window)?;
        let sample = self.sample(&flight, now);
        let opacity = normalize_opacity(flight.opacity.map(|fade| OpacityFade {
            from: sample.opacity.unwrap_or(fade.to),
            to: fade.to,
        }));
        Some(InterruptedFlight {
            window,
            frame: sample.frame,
            target: flight.to,
            opacity,
        })
    }

    /// Continue an interrupted flight toward `target` from the frame and
    /// opacity it was showing when interrupted.
    pub fn resume(&mut self, interrupted: InterruptedFlight, target: Rect, now: Instant) {
        self.flights.insert(
            interrupted.window,
            Flight {
                from: interrupted.frame,
                to: target,
                started_at: now,
                opacity: normalize_opacity(interrupted.opacity),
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
    /// in handle order. Flights reaching their duration emit `Arrived` with
    /// the exact target and are removed.
    pub fn advance(&mut self, now: Instant) -> Vec<TimelineFrame> {
        let mut steps = Vec::with_capacity(self.flights.len());
        let mut finished = Vec::new();
        for (&window, flight) in &self.flights {
            if now.saturating_duration_since(flight.started_at) >= self.spec.duration {
                steps.push(TimelineFrame::Arrived {
                    window,
                    frame: flight.to,
                    opacity: flight.opacity.map(|fade| fade.to),
                });
                finished.push(window);
            } else {
                let sample = self.sample(flight, now);
                steps.push(TimelineFrame::Moving {
                    window,
                    frame: sample.frame,
                    opacity: sample.opacity,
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

    fn sample(&self, flight: &Flight, now: Instant) -> TimelineSample {
        let elapsed = now.saturating_duration_since(flight.started_at);
        let progress = if self.spec.duration.is_zero() {
            1.0
        } else {
            (elapsed.as_secs_f64() / self.spec.duration.as_secs_f64()).clamp(0.0, 1.0)
        };
        let eased = ease_standin_flight(progress);
        TimelineSample {
            frame: interpolate_frame(flight.from, flight.to, eased),
            opacity: flight
                .opacity
                .map(|fade| interpolate_opacity(fade.from, fade.to, eased)),
        }
    }
}

fn normalize_opacity(opacity: Option<OpacityFade>) -> Option<OpacityFade> {
    opacity.map(|fade| OpacityFade {
        from: fade.from.clamp(0.0, 1.0),
        to: fade.to.clamp(0.0, 1.0),
    })
}
