//! Display refresh rate → frame-rate ceiling (ADR-0046 §2).
//!
//! A per-frame animation may not run faster than the display it moves on:
//! the engine reads each display's refresh rate through the read port and
//! clamps it into the frame-rate range this module owns. Reading the rate is
//! the adapter's job; deciding what a readable rate means is a product
//! choice, so it lives here as a pure function the engine can call without a
//! desktop and a test can call without a display.

/// Slowest frame rate a per-frame animation may be capped to.
pub const FRAME_RATE_MIN_HZ: u32 = 30;

/// Fastest frame rate a per-frame animation may be capped to, whatever the
/// display reports.
pub const FRAME_RATE_MAX_HZ: u32 = 120;

/// Highest refresh rate still treated as a measurement rather than a read
/// failure. No shipping display refreshes faster than this; a larger value is
/// an uninitialized mode or a driver placeholder.
pub const REFRESH_RATE_SANITY_MAX_HZ: f64 = 240.0;

/// A refresh rate the caller may use, or `None` when the number cannot be a
/// measurement.
///
/// `0` (and every other non-positive value) is what a mode reports when the
/// host cannot answer, so it must never reach a frame-rate decision as a real
/// ceiling. Adapters that read a raw number from the platform map it through
/// this function before answering the port.
pub fn sane_refresh_rate_hz(raw: f64) -> Option<f64> {
    (raw.is_finite() && raw > 0.0 && raw <= REFRESH_RATE_SANITY_MAX_HZ).then_some(raw)
}

/// The frame-rate ceiling for one display, clamped into
/// [`FRAME_RATE_MIN_HZ`]`..=`[`FRAME_RATE_MAX_HZ`].
///
/// `refresh_rate_hz` is the display's measured rate, `None` when the platform
/// cannot read it. An unreadable rate falls back to `fallback_hz` — the engine
/// loop rate — which is clamped like any other candidate, so the fallback can
/// never escape the frame-rate range either. A rate below the floor (a
/// low-power mode) caps at the floor rather than at zero: the animation still
/// has to run.
///
/// A measured rate is rounded to the nearest hertz rather than truncated: a
/// 60 Hz panel commonly reports 59.94 and a 120 Hz panel 119.88, so
/// truncating would cap those displays at 59 / 119 — below every rung the
/// animation ladder offers above the floor.
pub fn frame_rate_ceiling_hz(refresh_rate_hz: Option<f64>, fallback_hz: u32) -> u32 {
    let candidate_hz = refresh_rate_hz
        .and_then(sane_refresh_rate_hz)
        .map_or(fallback_hz, |hz| hz.round() as u32);
    candidate_hz.clamp(FRAME_RATE_MIN_HZ, FRAME_RATE_MAX_HZ)
}

#[cfg(test)]
mod tests {
    use super::{frame_rate_ceiling_hz, sane_refresh_rate_hz};

    const LOOP_HZ: u32 = 60;

    #[test]
    fn readable_rates_become_the_ceiling() {
        assert_eq!(frame_rate_ceiling_hz(Some(60.0), LOOP_HZ), 60);
        assert_eq!(frame_rate_ceiling_hz(Some(90.0), LOOP_HZ), 90);
        assert_eq!(frame_rate_ceiling_hz(Some(120.0), LOOP_HZ), 120);
    }

    #[test]
    fn unreadable_rate_falls_back_to_the_loop_rate() {
        assert_eq!(frame_rate_ceiling_hz(None, LOOP_HZ), 60);
    }

    #[test]
    fn ceiling_is_clamped_into_the_frame_rate_range() {
        assert_eq!(frame_rate_ceiling_hz(Some(144.0), LOOP_HZ), 120);
        assert_eq!(frame_rate_ceiling_hz(Some(24.0), LOOP_HZ), 30);
        assert_eq!(
            frame_rate_ceiling_hz(None, 240),
            120,
            "a loop rate above the range is clamped too"
        );
        assert_eq!(frame_rate_ceiling_hz(None, 10), 30);
    }

    #[test]
    fn impossible_rates_are_read_failures_not_ceilings() {
        for raw in [0.0, -60.0, 300.0, f64::NAN, f64::INFINITY] {
            assert_eq!(sane_refresh_rate_hz(raw), None, "raw {raw}");
            assert_eq!(
                frame_rate_ceiling_hz(Some(raw), LOOP_HZ),
                LOOP_HZ,
                "raw {raw}"
            );
        }
        assert_eq!(sane_refresh_rate_hz(240.0), Some(240.0));
    }

    #[test]
    fn fractional_rate_rounds_to_the_nearest_hertz() {
        assert_eq!(frame_rate_ceiling_hz(Some(59.94), LOOP_HZ), 60);
        assert_eq!(frame_rate_ceiling_hz(Some(119.88), LOOP_HZ), 120);
    }
}
