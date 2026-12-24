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

#[cfg(test)]
mod tests {
    use super::sane_refresh_rate_hz;

    #[test]
    fn impossible_rates_are_read_failures_not_ceilings() {
        for raw in [0.0, -60.0, 300.0, f64::NAN, f64::INFINITY] {
            assert_eq!(sane_refresh_rate_hz(raw), None, "raw {raw}");
        }
        assert_eq!(sane_refresh_rate_hz(240.0), Some(240.0));
    }
}
