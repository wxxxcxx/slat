//! Pure layout geometry: tolerances, offscreen anchors, and the attainment
//! outcome for one container slot.

use crate::protocol::MINIMUM_SIZE_SHRINK_SLACK;
use crate::{Rect, SizeConstraints, compute_placement};

pub const ORIGIN_TOLERANCE: f64 = 1.0;
pub const SIZE_TOLERANCE: f64 = 2.0;

/// Whether two rectangles agree within the layout tolerances: 1pt on each
/// origin coordinate and 2pt on each size dimension. A difference exactly at
/// the tolerance counts as equal.
pub fn rectangles_within_tolerance(expected: Rect, actual: Rect) -> bool {
    (expected.origin.x - actual.origin.x).abs() <= ORIGIN_TOLERANCE
        && (expected.origin.y - actual.origin.y).abs() <= ORIGIN_TOLERANCE
        && (expected.size.width - actual.size.width).abs() <= SIZE_TOLERANCE
        && (expected.size.height - actual.size.height).abs() <= SIZE_TOLERANCE
}

/// Pure attainment outcome for one container slot under binding size
/// constraints. The variants carry only geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlacementOutcome {
    Normal { frame: Rect },
    Centered { frame: Rect, container_rect: Rect },
    BelowMinimum { container_rect: Rect },
}

/// Evaluate the placement a container slot attains under `constraints`:
///
/// - a slot clearly below a known minimum on either axis is `BelowMinimum`;
/// - otherwise the clamped-and-centred frame from [`compute_placement`] is
///   `Centered` when it differs from the container and `Normal` when the
///   container frame itself fits.
pub fn evaluate_placement(container_rect: Rect, constraints: SizeConstraints) -> PlacementOutcome {
    let min_width = constraints.min.map(|min| min.width).unwrap_or(0.0);
    let min_height = constraints.min.map(|min| min.height).unwrap_or(0.0);
    let width = container_rect.size.width;
    let height = container_rect.size.height;
    let beyond_minimum = (min_width > 0.0 && width < min_width - MINIMUM_SIZE_SHRINK_SLACK)
        || (min_height > 0.0 && height < min_height - MINIMUM_SIZE_SHRINK_SLACK);
    if beyond_minimum {
        return PlacementOutcome::BelowMinimum { container_rect };
    }
    let frame = compute_placement(container_rect, constraints);
    if frame == container_rect {
        PlacementOutcome::Normal { frame }
    } else {
        PlacementOutcome::Centered {
            frame,
            container_rect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PlacementOutcome, evaluate_placement};
    use crate::{Rect, Size, SizeConstraints};

    fn slot() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 800.0)
    }

    #[test]
    fn placement_outcome_is_normal_when_constraints_fit() {
        assert_eq!(
            evaluate_placement(slot(), SizeConstraints::default()),
            PlacementOutcome::Normal { frame: slot() }
        );
    }

    #[test]
    fn placement_outcome_centres_an_over_maximum_slot() {
        let constraints = SizeConstraints {
            min: None,
            max: Some(Size::new(400.0, 800.0)),
        };
        assert_eq!(
            evaluate_placement(slot(), constraints),
            PlacementOutcome::Centered {
                frame: Rect::new(300.0, 0.0, 400.0, 800.0),
                container_rect: slot(),
            }
        );
    }

    #[test]
    fn placement_outcome_reports_a_slot_clearly_below_minimum() {
        let constraints = SizeConstraints {
            min: Some(Size::new(1200.0, 900.0)),
            max: None,
        };
        assert_eq!(
            evaluate_placement(slot(), constraints),
            PlacementOutcome::BelowMinimum {
                container_rect: slot(),
            }
        );
    }
}
