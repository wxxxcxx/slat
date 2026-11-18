//! Pure geometry rules for move and resize commands.

use crate::{FocusDirection, Rect};
use std::fmt;

pub const MOVE_STEP: f64 = 20.0;
pub const RESIZE_STEP: f64 = 20.0;
pub const SETTLE_TIMEOUT_MILLIS: u64 = 250;
pub const SETTLE_POLL_INTERVAL_MILLIS: u64 = 20;
const GEOMETRY_EPSILON: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GeometryOutcome {
    Applied,
    Clamped(Rect),
    Refused,
}

impl fmt::Display for GeometryOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Applied => formatter.write_str("applied"),
            Self::Refused => formatter.write_str("refused"),
            Self::Clamped(actual) => write!(
                formatter,
                "clamped(Rect(x: {}, y: {}, w: {}, h: {}))",
                swift_number(actual.origin.x),
                swift_number(actual.origin.y),
                swift_number(actual.size.width),
                swift_number(actual.size.height)
            ),
        }
    }
}

fn swift_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

pub struct FloatingGeometry;

impl FloatingGeometry {
    pub fn move_target(from: Rect, direction: FocusDirection) -> Rect {
        let mut target = from;
        match direction {
            FocusDirection::Left => target.origin.x -= MOVE_STEP,
            FocusDirection::Right => target.origin.x += MOVE_STEP,
            FocusDirection::Up => target.origin.y -= MOVE_STEP,
            FocusDirection::Down => target.origin.y += MOVE_STEP,
        }
        target
    }

    pub fn resize_target(from: Rect, direction: FocusDirection) -> Rect {
        let mut target = from;
        match direction {
            FocusDirection::Right => target.size.width += RESIZE_STEP,
            FocusDirection::Left => {
                target.size.width = (target.size.width - RESIZE_STEP).max(1.0);
                target.origin.x += RESIZE_STEP;
            }
            FocusDirection::Down => target.size.height += RESIZE_STEP,
            FocusDirection::Up => {
                target.size.height = (target.size.height - RESIZE_STEP).max(1.0);
                target.origin.y += RESIZE_STEP;
            }
        }
        target
    }

    pub fn outcome(before: Rect, requested: Rect, observed: Rect) -> GeometryOutcome {
        if Self::rects_equal(observed, requested) {
            GeometryOutcome::Applied
        } else if Self::rects_equal(observed, before) {
            GeometryOutcome::Refused
        } else {
            GeometryOutcome::Clamped(observed)
        }
    }

    pub fn rects_equal(lhs: Rect, rhs: Rect) -> bool {
        (lhs.origin.x - rhs.origin.x).abs() <= GEOMETRY_EPSILON
            && (lhs.origin.y - rhs.origin.y).abs() <= GEOMETRY_EPSILON
            && (lhs.size.width - rhs.size.width).abs() <= GEOMETRY_EPSILON
            && (lhs.size.height - rhs.size.height).abs() <= GEOMETRY_EPSILON
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FloatingGeometry, GeometryOutcome, MOVE_STEP, RESIZE_STEP, SETTLE_POLL_INTERVAL_MILLIS,
        SETTLE_TIMEOUT_MILLIS,
    };
    use crate::{FocusDirection, Rect};

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect::new(x, y, width, height)
    }

    #[test]
    fn move_uses_a_fixed_twenty_point_step_on_one_axis() {
        let start = rect(100.0, 100.0, 400.0, 300.0);
        assert_eq!(MOVE_STEP, 20.0);
        assert_eq!(
            FloatingGeometry::move_target(start, FocusDirection::Left),
            rect(80.0, 100.0, 400.0, 300.0)
        );
        assert_eq!(
            FloatingGeometry::move_target(start, FocusDirection::Right),
            rect(120.0, 100.0, 400.0, 300.0)
        );
        assert_eq!(
            FloatingGeometry::move_target(start, FocusDirection::Up),
            rect(100.0, 80.0, 400.0, 300.0)
        );
        assert_eq!(
            FloatingGeometry::move_target(start, FocusDirection::Down),
            rect(100.0, 120.0, 400.0, 300.0)
        );
    }

    #[test]
    fn resize_moves_the_origin_only_when_the_far_edge_must_stay_fixed() {
        let start = rect(100.0, 100.0, 400.0, 300.0);
        assert_eq!(RESIZE_STEP, 20.0);
        assert_eq!(
            FloatingGeometry::resize_target(start, FocusDirection::Right),
            rect(100.0, 100.0, 420.0, 300.0)
        );
        assert_eq!(
            FloatingGeometry::resize_target(start, FocusDirection::Down),
            rect(100.0, 100.0, 400.0, 320.0)
        );
        assert_eq!(
            FloatingGeometry::resize_target(start, FocusDirection::Left),
            rect(120.0, 100.0, 380.0, 300.0)
        );
        assert_eq!(
            FloatingGeometry::resize_target(start, FocusDirection::Up),
            rect(100.0, 120.0, 400.0, 280.0)
        );
    }

    #[test]
    fn outcome_distinguishes_applied_refused_and_partial_clamp() {
        let before = rect(0.0, 0.0, 900.0, 922.0);
        assert_eq!(
            FloatingGeometry::outcome(
                before,
                rect(20.0, 0.0, 900.0, 922.0),
                rect(20.0, 0.0, 900.0, 922.0),
            ),
            GeometryOutcome::Applied
        );
        assert_eq!(
            FloatingGeometry::outcome(before, rect(0.0, 0.0, 5000.0, 5000.0), before,),
            GeometryOutcome::Refused
        );
        assert_eq!(
            FloatingGeometry::outcome(
                before,
                rect(0.0, 0.0, 5000.0, 5000.0),
                rect(0.0, 0.0, 5000.0, 922.0),
            ),
            GeometryOutcome::Clamped(rect(0.0, 0.0, 5000.0, 922.0))
        );
    }

    #[test]
    fn sub_point_geometry_noise_counts_as_equal() {
        assert!(FloatingGeometry::rects_equal(
            rect(10.0, 10.0, 100.0, 100.0),
            rect(10.4, 10.4, 100.4, 100.4)
        ));
        assert!(!FloatingGeometry::rects_equal(
            rect(10.0, 10.0, 100.0, 100.0),
            rect(12.0, 10.0, 100.0, 100.0)
        ));
    }

    #[test]
    fn geometry_tolerance_includes_the_exact_one_point_boundary() {
        let expected = rect(10.0, 20.0, 100.0, 200.0);
        for observed in [
            rect(11.0, 20.0, 100.0, 200.0),
            rect(10.0, 21.0, 100.0, 200.0),
            rect(10.0, 20.0, 101.0, 200.0),
            rect(10.0, 20.0, 100.0, 201.0),
        ] {
            assert!(FloatingGeometry::rects_equal(expected, observed));
        }
        assert!(!FloatingGeometry::rects_equal(
            expected,
            rect(12.0, 20.0, 100.0, 200.0)
        ));
    }

    #[test]
    fn settle_window_outlasts_measured_ax_latency() {
        let timeout = SETTLE_TIMEOUT_MILLIS;
        let poll_interval = SETTLE_POLL_INTERVAL_MILLIS;
        assert_eq!(timeout, 250);
        assert!(poll_interval < timeout);
    }
}
