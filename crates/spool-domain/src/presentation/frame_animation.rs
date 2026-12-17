//! Frame Animation (ADR-0046): the engine's own layout-transition timeline.
//!
//! A layout pass decides only the target frame and the transition intent; the
//! engine loop interpolates the intermediate frames itself and writes them to
//! the real window one frame at a time. Every number that shapes that
//! timeline — duration, easing, per-frame write budget and the allowed frame
//! rate — lives here as a presentation constant, so tuning never touches the
//! daemon's structure. The daemon owns the clock: it passes an absolute
//! `Instant` in, this module only answers "which frame, at which rate, with
//! how many writes".

use crate::{
    LAYOUT_TRANSITION_DURATION_DEFAULT_MS, LayoutConfig, ORIGIN_TOLERANCE, Rect, SIZE_TOLERANCE,
    WriteAxes,
};
use std::time::Duration;

/// Slowest allowed frame rate: 30 Hz is the floor where motion still reads as
/// motion; below it a transition looks like a slideshow.
pub const FRAME_ANIMATION_MIN_HZ: u32 = 30;

/// Fastest allowed frame rate before the display refresh rate caps it.
pub const FRAME_ANIMATION_MAX_HZ: u32 = 120;

/// Frames the rate ladder steps through between the floor and the ceiling.
pub const FRAME_ANIMATION_HZ_LADDER: [u32; 4] = [30, 60, 90, 120];

/// Most platform write operations (ADR-0046 2026-12-06 Amendment: the budget
/// is counted in writes, not windows — 1 for a single-axis write, 3 for a
/// whole `size → position → size` frame). The measured two-window exchange
/// cost (p90 19.6 ms / max 50 ms) is why the budget exists at all.
pub const FRAME_ANIMATION_MAX_WRITES_PER_FRAME: usize = 2;

/// How many times the end check rewrites a frame that missed its target
/// before it reports one diagnostic and stops (bounded, never a loop).
pub const FRAME_ANIMATION_VERIFY_ATTEMPTS: u8 = 2;

/// Margin on the animation guard beyond the timeline: the end check's
/// bounded rewrite ticks fit inside it, so a guard never expires under a
/// timeline that is still verifying.
pub const FRAME_ANIMATION_GUARD_MARGIN: Duration = Duration::from_millis(400);

/// The rate a fresh timeline starts at, before any measured frame.
pub const FRAME_ANIMATION_DEFAULT_HZ: u32 = 60;

/// Consecutive over-budget frames before the rate drops one rung.
pub const FRAME_ANIMATION_DOWNSHIFT_AFTER: u32 = 2;

/// Consecutive frames with headroom before the rate climbs one rung.
pub const FRAME_ANIMATION_UPSHIFT_AFTER: u32 = 4;

/// Whether the configuration enables layout animation at all: both the
/// window-frame animation switch and a non-zero transition timeline spec must
/// be present. The single predicate every layout path consults.
pub fn is_layout_animation_enabled(config: &LayoutConfig) -> bool {
    config.window_frame_animation && FrameAnimationSpec::from_layout_config(config).is_some()
}

/// The frame-animation parameters one layout transition runs with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameAnimationSpec {
    pub duration: Duration,
    pub min_hz: u32,
    pub max_hz: u32,
    pub max_writes_per_frame: usize,
    pub verify_attempts: u8,
}

impl FrameAnimationSpec {
    /// The default timeline parameters with `duration` substituted. The only
    /// config-driven number is the duration (ADR-0046 §2); easing, the rate
    /// ladder, the write budget and the bounded end check stay presentation
    /// constants.
    pub const fn layout_transition(duration: Duration) -> Self {
        Self {
            duration,
            min_hz: FRAME_ANIMATION_MIN_HZ,
            max_hz: FRAME_ANIMATION_MAX_HZ,
            max_writes_per_frame: FRAME_ANIMATION_MAX_WRITES_PER_FRAME,
            verify_attempts: FRAME_ANIMATION_VERIFY_ATTEMPTS,
        }
    }

    /// The spec the built-in configuration selects: the default duration.
    pub const LAYOUT_TRANSITION: Self = Self::layout_transition(Duration::from_millis(
        LAYOUT_TRANSITION_DURATION_DEFAULT_MS as u64,
    ));

    /// The timeline a disabled configuration resolves to: zero duration, which
    /// [`Self::progress`] and [`Self::finished`] already treat as complete.
    pub const DISABLED: Self = Self::layout_transition(Duration::ZERO);

    /// The layout-transition spec `config` selects, `None` when layout
    /// animation is off (`layoutTransitionAnimation = false`, or a zero
    /// `layoutTransitionDurationMs` — the two are equivalent). This is the
    /// single place a configuration becomes a timeline: the daemon's
    /// presentation choice and its per-frame driver both read it, so they
    /// cannot disagree about whether animation exists.
    pub fn from_layout_config(config: &LayoutConfig) -> Option<Self> {
        if !config.layout_transition_animation || config.layout_transition_duration_ms == 0 {
            return None;
        }
        Some(Self::layout_transition(Duration::from_millis(u64::from(
            config.layout_transition_duration_ms,
        ))))
    }

    /// The eased progress of `elapsed` through the timeline, clamped to
    /// `0.0..=1.0`. An animation whose duration is zero is already finished.
    pub fn progress(&self, elapsed: Duration) -> f64 {
        if self.duration.is_zero() {
            return 1.0;
        }
        (elapsed.as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }

    /// The frame to write at `elapsed`: the eased interpolation of `from`
    /// toward `to`.
    pub fn frame(&self, from: Rect, to: Rect, elapsed: Duration) -> Rect {
        interpolate_frame(from, to, ease_out_cubic(self.progress(elapsed)))
    }

    /// Whether `elapsed` has reached the end of the timeline.
    pub fn finished(&self, elapsed: Duration) -> bool {
        elapsed >= self.duration
    }

    /// The frame interval for `hz`, clamped into this spec's rate range.
    pub fn interval(&self, hz: u32) -> Duration {
        let hz = hz.clamp(self.min_hz, self.max_hz);
        Duration::from_secs_f64(1.0 / f64::from(hz))
    }
}

/// The default easing curve: fast at the start, gently settling at the end
/// (the widely shared WM choice — Hyprland, komorebi, Rectangle).
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Interpolate `from` → `to` at `t` (already eased, `0.0..=1.0`). The result
/// keeps every axis independent, so a move-only or resize-only transition
/// never nudges the axis that did not change.
pub fn interpolate_frame(from: Rect, to: Rect, t: f64) -> Rect {
    let t = t.clamp(0.0, 1.0);
    Rect::new(
        from.origin.x + (to.origin.x - from.origin.x) * t,
        from.origin.y + (to.origin.y - from.origin.y) * t,
        from.size.width + (to.size.width - from.size.width) * t,
        from.size.height + (to.size.height - from.size.height) * t,
    )
}

/// The axes one in-flight frame write has to send, `None` when the frame did
/// not move past the per-axis tolerances and owes no write at all.
///
/// A both-axes frame is a whole-frame write: the platform's `Full` protocol
/// is `size → position → size`, which is what keeps a large position jump from
/// being swallowed by the relayout a size write triggers.
pub fn frame_write_axes(from: Rect, to: Rect) -> Option<WriteAxes> {
    match axes_within_tolerance(from, to) {
        (true, true) => Some(WriteAxes::Full),
        (true, false) => Some(WriteAxes::PositionOnly),
        (false, true) => Some(WriteAxes::SizeOnly),
        (false, false) => None,
    }
}

/// Which axes of the frame changed, at either the mid-flight tolerance or an
/// exact comparison. Every axis classifier in this module reads this one
/// judgment.
fn axes_within_tolerance(from: Rect, to: Rect) -> (bool, bool) {
    let origin_off = (from.origin.x - to.origin.x).abs() > ORIGIN_TOLERANCE
        || (from.origin.y - to.origin.y).abs() > ORIGIN_TOLERANCE;
    let size_off = (from.size.width - to.size.width).abs() > SIZE_TOLERANCE
        || (from.size.height - to.size.height).abs() > SIZE_TOLERANCE;
    (origin_off, size_off)
}

/// Which axes of the frame differ exactly (no tolerance).
fn axes_exact(from: Rect, to: Rect) -> (bool, bool) {
    (
        from.origin.x != to.origin.x || from.origin.y != to.origin.y,
        from.size.width != to.size.width || from.size.height != to.size.height,
    )
}

/// The axes the final landing write has to send so the window ends on the
/// *exact* target frame, `None` when it is already exact.
///
/// Unlike [`frame_write_axes`] this compares strictly, not within tolerance:
/// the end check writes the target the user will actually see, so a frame
/// that is "close enough" mid-flight still lands pixel-exact.
pub fn landing_write_axes(from: Rect, to: Rect) -> Option<WriteAxes> {
    match axes_exact(from, to) {
        (true, true) => Some(WriteAxes::Full),
        (true, false) => Some(WriteAxes::PositionOnly),
        (false, true) => Some(WriteAxes::SizeOnly),
        (false, false) => None,
    }
}

/// How many platform writes one frame write costs. A narrowed axis is one
/// write; a whole frame is the `size → position → size` protocol, three.
pub fn frame_write_operations(axes: WriteAxes) -> usize {
    match axes {
        WriteAxes::PositionOnly | WriteAxes::SizeOnly => 1,
        WriteAxes::Full => 3,
    }
}

/// The next frame rate after one measured frame: a run of over-budget frames
/// drops one ladder rung, a longer run with headroom climbs one, anything in
/// between keeps the current rate. `ceiling_hz` is the display/loop cap.
pub fn frame_hz_after(
    spec: &FrameAnimationSpec,
    current_hz: u32,
    over_budget_streak: u32,
    headroom_streak: u32,
    ceiling_hz: u32,
) -> u32 {
    let ceiling = ceiling_hz.clamp(spec.min_hz, spec.max_hz);
    let current = current_hz.clamp(spec.min_hz, ceiling);
    if over_budget_streak >= FRAME_ANIMATION_DOWNSHIFT_AFTER {
        return lower_rung(current, spec.min_hz);
    }
    if headroom_streak >= FRAME_ANIMATION_UPSHIFT_AFTER {
        return raise_rung(current, ceiling);
    }
    current
}

/// The rung below `current` (never below `floor`).
fn lower_rung(current: u32, floor: u32) -> u32 {
    FRAME_ANIMATION_HZ_LADDER
        .iter()
        .copied()
        .rfind(|hz| *hz < current && *hz >= floor)
        .or_else(|| {
            FRAME_ANIMATION_HZ_LADDER
                .iter()
                .copied()
                .find(|hz| *hz >= floor)
        })
        .unwrap_or(floor)
        .min(current)
}

/// The rung above `current` (never above `ceiling`).
fn raise_rung(current: u32, ceiling: u32) -> u32 {
    FRAME_ANIMATION_HZ_LADDER
        .iter()
        .copied()
        .find(|hz| *hz > current && *hz <= ceiling)
        .unwrap_or(ceiling)
        .max(current)
}

/// How many platform writes this frame may spend.
///
/// Two writes by default (`2` windows × one narrowed axis, or one whole-frame
/// `size → position → size` plus its follow-up); see
/// [`frame_write_operations`]. A frame that already overran its interval
/// leaves room for one write only: the next frame staggers the windows
/// instead of stacking them on one tick, and a cheap frame spends the full
/// budget again.
pub fn frame_write_budget(
    spec: &FrameAnimationSpec,
    measured_cost: Option<Duration>,
    hz: u32,
) -> usize {
    match measured_cost {
        Some(cost) if cost > spec.interval(hz) => 1,
        _ => spec.max_writes_per_frame.max(1),
    }
}
