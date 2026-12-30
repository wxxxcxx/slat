//! Animation math tests moved from slat-domain presentation tests.

use crate::{ease_out_cubic, interpolate_frame};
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
