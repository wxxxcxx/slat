use super::iohid::{augmented_dock_swipe, companion_gesture_event};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventTapLocation};
use std::time::{Duration, Instant};

/// Private CGEvent fields used by the SIP-on gesture yabai ships.
/// They are not public API and may move between macOS releases; the switch
/// reports a failure instead of guessing when the readback never settles.
pub(super) const GESTURE_EVENT_TYPE: CGEventField = CGEventField(55);
pub(super) const GESTURE_HID_TYPE: CGEventField = CGEventField(110);
pub(super) const SWIPE_MOTION: CGEventField = CGEventField(123);
pub(super) const SWIPE_PROGRESS: CGEventField = CGEventField(124);
pub(super) const SWIPE_POSITION_X: CGEventField = CGEventField(125);
pub(super) const SWIPE_VELOCITY_X: CGEventField = CGEventField(129);
pub(super) const GESTURE_PHASE: CGEventField = CGEventField(132);
/// Animated transport keycodes (virtual key 0x7b/0x7c). Values and flags are
/// the ones measured in `.scratch/space-switch-animation/prototype.md`.
pub(super) const LEFT_ARROW_KEYCODE: u16 = 0x7b;
pub(super) const RIGHT_ARROW_KEYCODE: u16 = 0x7c;

/// `kCGSEventDockControl`: the event the Dock reads the swipe from.
pub(super) const DOCK_CONTROL_EVENT_TYPE: i64 = 30;
/// `kCGSEventGesture`: macOS 27 requires one of these right after every
/// DockControl event; a lone DockControl event is dropped without it.
pub(super) const COMPANION_GESTURE_EVENT_TYPE: i64 = 29;
/// `kIOHIDEventTypeDockSwipe`.
pub(super) const DOCK_SWIPE_HID_TYPE: i64 = 23;
/// `kCGGestureMotionHorizontal`.
pub(super) const HORIZONTAL_SWIPE_MOTION: i64 = 1;

pub(super) const SWIPE_PHASE_BEGAN: u8 = 1;
pub(super) const SWIPE_PHASE_CHANGED: u8 = 2;
pub(super) const SWIPE_PHASE_ENDED: u8 = 4;

/// The progress and fling values from the construction measured on macOS 27
/// (`.scratch/space-restore-bug/gesture-landing.md`): 10/10 switches in
/// 56–80 ms with no double-Space composite. The progress is deliberately not
/// near zero: `1e-4` switches but lands on a black Space. Only `instant` uses
/// this flat value; `stretch` must run an increasing curve instead.
const SWIPE_PROGRESS_VALUE: f64 = 0.1;
/// Peak amplitude of the stretch curve (prototype §推荐参数). A constant 0.1
/// produces a stationary offset, not an animation.
const STRETCH_PROGRESS_AMPLITUDE: f64 = 0.9;
/// Interval between stretch events, about 60 Hz (prototype §推荐参数).
pub(super) const STRETCH_STEP_INTERVAL: Duration = Duration::from_millis(16);
/// Pause between the full sequences of two Spaces in one switch. The duration
/// is not multiplied by `delta`; the prototype measured T=250/delta=2 at 344 ms.
pub(super) const STRETCH_GROUP_GAP: Duration = Duration::from_millis(30);
pub(super) const SWIPE_POSITION_VALUE: f64 = 0.1;
const SWIPE_FLING_VELOCITY: f64 = 9999.0;

/// One phase of one swipe step, carrying the values the macOS 27 Dock accepts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DockSwipeStep {
    pub(super) phase: u8,
    pub(super) progress: f64,
    pub(super) velocity_x: f64,
}

/// Direction of the synthetic swipe, stated for natural scrolling on (the
/// system default): moving right in this display's Space order posts negative
/// progress and velocity. The measured construction did not flip that sign
/// when natural scrolling is off; such a machine fails the readback instead of
/// reporting a backwards switch as success.
fn swipe_direction(delta: isize) -> f64 {
    if delta > 0 { -1.0 } else { 1.0 }
}

/// The flat-progress triplet preserved exactly from the original construction:
/// one began → changed → ended group per Space (`instant`, and a zero-duration
/// `stretch`).
fn instant_swipe_steps(delta: isize) -> Vec<DockSwipeStep> {
    let direction = swipe_direction(delta);
    let progress = direction * SWIPE_PROGRESS_VALUE;
    let mut steps = Vec::with_capacity(3 * delta.unsigned_abs());
    for _ in 0..delta.unsigned_abs() {
        for phase in [SWIPE_PHASE_BEGAN, SWIPE_PHASE_CHANGED, SWIPE_PHASE_ENDED] {
            steps.push(DockSwipeStep {
                phase,
                progress,
                velocity_x: if phase == SWIPE_PHASE_ENDED {
                    direction * SWIPE_FLING_VELOCITY
                } else {
                    0.0
                },
            });
        }
    }
    steps
}

/// Number of changed-phase ticks for a stretch duration: `round(T / 16 ms)`.
/// Zero duration means no stretch at all (the caller falls back to one instant
/// group), but the mode itself is unchanged.
pub(super) fn stretch_step_count(duration_ms: u32) -> usize {
    let interval = STRETCH_STEP_INTERVAL.as_millis() as u32;
    ((duration_ms as f64 / interval as f64).round()) as usize
}

/// Ease-in-out progress for tick `i` of `steps` (prototype §推荐参数):
/// `direction * 0.9 * (0.5 - 0.5 * cos(pi * i / steps))`.
fn stretch_progress(direction: f64, i: usize, steps: usize) -> f64 {
    if steps == 0 {
        return 0.0;
    }
    let u = i as f64 / steps as f64;
    direction * STRETCH_PROGRESS_AMPLITUDE * (0.5 - 0.5 * (std::f64::consts::PI * u).cos())
}

/// One full stretch sequence: began at progress(0), then `steps` changed
/// events with increasing progress, then ended carrying the last progress and
/// the direction's fling velocity. `delta > 1` repeats this sequence once per
/// Space with a 30 ms gap between groups, never a longer per-group duration.
fn stretch_swipe_steps(delta: isize, duration_ms: u32) -> Vec<DockSwipeStep> {
    let direction = swipe_direction(delta);
    let steps = stretch_step_count(duration_ms);
    let groups = delta.unsigned_abs();
    let mut events = Vec::with_capacity(groups * (steps + 2));
    for _ in 0..groups {
        events.extend(stretch_group_steps_for_direction(direction, steps));
    }
    events
}

/// One stretch group's events for a known direction and tick count.
fn stretch_group_steps_for_direction(direction: f64, steps: usize) -> Vec<DockSwipeStep> {
    let mut events = Vec::with_capacity(steps + 2);
    events.push(DockSwipeStep {
        phase: SWIPE_PHASE_BEGAN,
        progress: stretch_progress(direction, 0, steps),
        velocity_x: 0.0,
    });
    for i in 0..steps {
        events.push(DockSwipeStep {
            phase: SWIPE_PHASE_CHANGED,
            progress: stretch_progress(direction, i, steps),
            velocity_x: 0.0,
        });
    }
    events.push(DockSwipeStep {
        phase: SWIPE_PHASE_ENDED,
        progress: stretch_progress(direction, steps, steps),
        velocity_x: direction * SWIPE_FLING_VELOCITY,
    });
    events
}

/// Delay before each event of a stretch switch, one entry per built event.
///
/// The whole switch is paced against a single cumulative deadline inside one
/// `duration_ms` window, exactly like the prototype: group 1 spreads
/// `began → ended` across T, and every later group waits [`STRETCH_GROUP_GAP`]
/// and then posts immediately because the shared deadline has already passed.
/// So `delta=2` costs about `T + 30 ms`, not `2T`; the configured duration is
/// never multiplied by delta.
///
/// This is pure scheduling arithmetic (posting time is not modelled); the
/// caller paces each real event against the accumulated deadline so real
/// posting overhead does not stretch the window either.
pub(super) fn stretch_pacing(delta: isize, duration_ms: u32) -> Vec<Duration> {
    let steps = stretch_step_count(duration_ms);
    let per_group = steps + 2;
    let groups = delta.unsigned_abs();
    let mut delays = Vec::with_capacity(groups * per_group);
    let mut scheduled = Duration::ZERO;
    for group in 0..groups {
        for index in 0..per_group {
            let target =
                Duration::from_millis((index as u64 * u64::from(duration_ms)) / (steps as u64 + 1));
            // The gap before a later group belongs to that group's first
            // event, so there is exactly one delay per built event.
            let gap = if index == 0 && group > 0 {
                STRETCH_GROUP_GAP
            } else {
                Duration::ZERO
            };
            let wait = gap + target.saturating_sub(scheduled + gap);
            delays.push(wait);
            scheduled += wait;
        }
    }
    delays
}

/// The full event sequence for one switch. `instant` (and a zero-duration
/// `stretch`) keeps the original began → changed → ended triplet per Space.
#[cfg(test)]
pub(super) fn dock_swipe_steps(
    delta: isize,
    mode: slat_platform_api::legacy::SpaceSwitchAnimation,
    duration_ms: u32,
) -> Vec<DockSwipeStep> {
    if delta == 0 {
        return Vec::new();
    }
    if mode == slat_platform_api::legacy::SpaceSwitchAnimation::Stretch && duration_ms > 0 {
        stretch_swipe_steps(delta, duration_ms)
    } else {
        instant_swipe_steps(delta)
    }
}

/// Pre-build and augment every event before posting any: construction failure
/// must not leave the Dock inside a partial gesture.
fn build_gesture_pairs(
    steps: Vec<DockSwipeStep>,
) -> Option<Vec<(CFRetained<CGEvent>, CFRetained<CGEvent>)>> {
    let mut pairs = Vec::with_capacity(steps.len());
    for step in steps {
        let dock = augmented_dock_swipe(&step)?;
        let companion = companion_gesture_event()?;
        pairs.push((dock, companion));
    }
    Some(pairs)
}

fn post_pairs(pairs: Vec<(CFRetained<CGEvent>, CFRetained<CGEvent>)>) {
    for (dock, companion) in pairs {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&dock));
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&companion));
    }
}

/// The original instant switch: one flat triplet per Space, posted back to
/// back.
pub(super) fn post_native_space_gesture_instant(delta: isize) -> bool {
    if delta == 0 {
        return true;
    }
    let Some(pairs) = build_gesture_pairs(instant_swipe_steps(delta)) else {
        return false;
    };
    post_pairs(pairs);
    true
}

/// Pure pacing state for a stretch gesture: returns the remaining wait before
/// each scheduled group at the supplied tick time.
pub(crate) struct StretchPacer {
    started: Instant,
    scheduled: Duration,
    delays: std::collections::VecDeque<Duration>,
}

impl StretchPacer {
    pub(crate) fn new(delta: isize, duration_ms: u32, now: Instant) -> Self {
        Self {
            started: now,
            scheduled: Duration::ZERO,
            delays: stretch_pacing(delta, duration_ms).into(),
        }
    }

    /// Wait until the next group is due at `now`, or `None` when all groups
    /// have been scheduled.
    pub(crate) fn wait_before_next(&mut self, now: Instant) -> Option<Duration> {
        let delay = self.delays.pop_front()?;
        self.scheduled += delay;
        let elapsed = now.saturating_duration_since(self.started);
        Some(self.scheduled.saturating_sub(elapsed))
    }
}

/// A stretch switch: one event sequence per Space, all paced against a single
/// `duration_ms` deadline (so delta=2 does not double the animation) with a
/// 30 ms gap before each later group.
pub(super) fn post_native_space_gesture(delta: isize, duration_ms: u32) -> bool {
    if delta == 0 {
        return true;
    }
    if duration_ms == 0 {
        return post_native_space_gesture_instant(delta);
    }
    let Some(built) = build_gesture_pairs(stretch_swipe_steps(delta, duration_ms)) else {
        return false;
    };
    // Pace against the wall clock since the first post, not by summing nominal
    // sleeps: real posting overhead must not push a later group past the
    // shared deadline and stretch the whole switch.
    let mut pacer = StretchPacer::new(delta, duration_ms, std::time::Instant::now());
    for (dock, companion) in built {
        if let Some(wait) = pacer.wait_before_next(std::time::Instant::now())
            && !wait.is_zero()
        {
            super::dispatch::pump_run_loop_for(wait);
        }
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&dock));
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&companion));
    }
    true
}

/// The animated transport's key chord for one step.
pub(super) fn space_shortcut(delta: isize) -> Option<(u16, CGEventFlags)> {
    if delta == 0 {
        return None;
    }
    let keycode = if delta > 0 {
        RIGHT_ARROW_KEYCODE
    } else {
        LEFT_ARROW_KEYCODE
    };
    Some((
        keycode,
        CGEventFlags::MaskControl | CGEventFlags::MaskSecondaryFn,
    ))
}

/// The `system` transport: one Ctrl+Fn+arrow down/up pair per Space on the HID
/// tap. Flags are replaced, never merged, so a held `alt` from `switchSpace`
/// cannot ride along. `delta > 1` is left to the system to merge into one
/// animation; it is not split into separate posts with pauses.
pub(super) fn post_animated_space_shortcut(delta: isize) -> bool {
    let Some((keycode, flags)) = space_shortcut(delta) else {
        return true;
    };
    for _ in 0..delta.unsigned_abs() {
        for key_down in [true, false] {
            let Some(event) = CGEvent::new_keyboard_event(None, keycode, key_down) else {
                return false;
            };
            // Replace, never merge: a held `alt` from the space hotkey must
            // not ride along into the synthetic chord.
            CGEvent::set_flags(Some(&event), flags);
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
    true
}
