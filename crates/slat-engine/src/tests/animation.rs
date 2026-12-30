//! Animation math tests moved from slat-domain presentation tests.

use crate::{ease_out_cubic, ease_standin_flight, interpolate_frame, interpolate_opacity};
use slat_core::Rect;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// Interpolation starts at the source frame, ends exactly at the target, and
/// clamps outside the timeline.
#[test]
fn interpolation_starts_and_ends_on_the_endpoints() {
    let from = rect(100.0, 100.0, 200.0, 150.0);
    let to = rect(400.0, 300.0, 600.0, 450.0);
    assert_eq!(interpolate_frame(from, to, 0.0), from);
    assert_eq!(interpolate_frame(from, to, 1.0), to);
    assert_eq!(interpolate_frame(from, to, -1.0), from);
    assert_eq!(interpolate_frame(from, to, 2.0), to);
    let half = interpolate_frame(from, to, 0.5);
    assert_eq!(half.origin.x, 250.0);
    assert_eq!(half.size.width, 400.0);
}

/// Easing is anchored at both ends and monotonic in between; ease-out is
/// ahead of linear in the first half.
#[test]
fn easing_is_anchored_and_front_loaded() {
    assert_eq!(ease_out_cubic(0.0), 0.0);
    assert_eq!(ease_out_cubic(1.0), 1.0);
    assert!(ease_out_cubic(0.5) > 0.5);
    let mut previous = 0.0;
    for step in 0..=10 {
        let value = ease_out_cubic(f64::from(step) / 10.0);
        assert!(value >= previous);
        previous = value;
    }
}

/// The stand-in flight curve is the cubic bezier (0.33, 1.0, 0.68, 1.0) that
/// `CAMediaTimingFunction` used before the engine owned the timeline. Values
/// come from evaluating that bezier independently at the sample times.
#[test]
fn standin_flight_easing_matches_the_cubic_bezier_curve() {
    assert_eq!(ease_standin_flight(0.0), 0.0);
    assert_eq!(ease_standin_flight(1.0), 1.0);
    assert_eq!(ease_standin_flight(-0.5), 0.0);
    assert_eq!(ease_standin_flight(1.5), 1.0);
    let samples = [
        (0.1, 0.27209238533439833),
        (0.25, 0.5773418083117424),
        (0.5, 0.8722017480412668),
        (0.75, 0.9833839748520623),
    ];
    for (t, expected) in samples {
        let value = ease_standin_flight(t);
        assert!(
            (value - expected).abs() < 1e-9,
            "ease at {t}: {value} != {expected}"
        );
    }
    let mut previous = 0.0;
    for step in 0..=20 {
        let value = ease_standin_flight(f64::from(step) / 20.0);
        assert!(value >= previous, "curve must not regress");
        previous = value;
    }
}

/// Opacity interpolation is linear over the eased progress, clamps outside
/// its endpoints, and keeps both endpoints exact.
#[test]
fn opacity_interpolation_is_exact_at_the_endpoints_and_clamped() {
    assert_eq!(interpolate_opacity(0.0, 1.0, 0.0), 0.0);
    assert_eq!(interpolate_opacity(0.0, 1.0, 1.0), 1.0);
    assert_eq!(interpolate_opacity(0.0, 1.0, 0.25), 0.25);
    assert_eq!(interpolate_opacity(1.0, 0.0, 0.75), 0.25);
    assert_eq!(interpolate_opacity(0.2, 0.8, -1.0), 0.2);
    assert_eq!(interpolate_opacity(0.2, 0.8, 2.0), 0.8);
    assert_eq!(interpolate_opacity(0.5, 0.5, 0.5), 0.5);
}
