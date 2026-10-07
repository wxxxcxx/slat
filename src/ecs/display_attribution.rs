//! One pure geometric rule for attributing a window frame to a display.
//!
//! This module has no ECS or manager dependency: it operates on
//! `(CGDirectDisplayID, IRect)` pairs so both the retained-state projection and
//! the exit-restore path ask the same question of the same code. It answers
//! geometry only; layout membership is a separate authority and is never
//! derived here.
//!
//! Contract for attribution callers (the state projection and the inspection
//! projection): the candidate rectangles must be `Display::screen_area()`. A
//! window in the menu-bar band is still on its display, so `safe_area()` and
//! `checked_viewport()` — viewport shapes that exclude the band — must never be
//! fed into this path. The returned rectangle is the winning *intersection*,
//! not the display's viewport; a caller that needs the viewport must look the
//! id back up in its own candidate list, which assumes candidate ids are unique
//! (there is exactly one `Display` per `CGDirectDisplayID`).

use std::cmp::Reverse;

use bevy::math::IRect;
use objc2_core_graphics::CGDirectDisplayID;

/// The display whose screen area overlaps `frame` by the largest positive area.
///
/// The winner is decided by intersection area; equal areas resolve to the
/// smallest display id, so the answer does not depend on iteration order. A
/// candidate whose intersection has zero width or height is not considered, and
/// `None` means no candidate overlaps with positive area at all.
///
/// The areas are computed in `i64`, so a frame and display that each span the
/// full `i32` range on one axis cannot overflow the comparison.
#[must_use]
pub(crate) fn best_overlapping_display(
    frame: IRect,
    candidates: impl IntoIterator<Item = (CGDirectDisplayID, IRect)>,
) -> Option<(CGDirectDisplayID, IRect)> {
    // The running best, keyed by `(area, Reverse(id))` so a larger area wins
    // and a tie goes to the smaller id.
    type Best = (
        (i64, Reverse<CGDirectDisplayID>),
        (CGDirectDisplayID, IRect),
    );

    candidates
        .into_iter()
        .filter_map(|(id, screen)| {
            let overlap = frame.intersect(screen);
            // `intersect` collapses min over max on each axis, so both extents
            // are non-negative; `i64` keeps a full-`i32`-range axis exact.
            let width = i64::from(overlap.max.x) - i64::from(overlap.min.x);
            let height = i64::from(overlap.max.y) - i64::from(overlap.min.y);
            let area = width * height;
            (area > 0).then_some(((area, Reverse(id)), (id, overlap)))
        })
        .fold(None, |best: Option<Best>, candidate| match best {
            Some(previous) if previous.0 > candidate.0 => Some(previous),
            _ => Some(candidate),
        })
        .map(|(_, winner)| winner)
}

/// Whether the winning intersection is wider than `sliver_width`.
///
/// Only width decides this: [`best_overlapping_display`] has already required a
/// positive area, so height is positive. The comparison is done in `i64` so a
/// full-`i32`-range width cannot overflow.
#[must_use]
pub(crate) fn shows_more_than_sliver(overlap: IRect, sliver_width: i32) -> bool {
    i64::from(overlap.max.x) - i64::from(overlap.min.x) > i64::from(sliver_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (a) Equal areas resolve to the smallest id whichever order the
    /// candidates arrive in. The old `max_by_key` picked the last of an
    /// iteration-order tie, so one of these two calls fails on it.
    #[test]
    fn equal_area_ties_resolve_to_the_smallest_id_in_any_order() {
        let left = (1, IRect::new(0, 0, 5, 10));
        let right = (2, IRect::new(5, 0, 10, 10));
        let frame = IRect::new(0, 0, 10, 10);
        assert_eq!(
            best_overlapping_display(frame, [left, right]),
            Some((1, IRect::new(0, 0, 5, 10)))
        );
        assert_eq!(
            best_overlapping_display(frame, [right, left]),
            Some((1, IRect::new(0, 0, 5, 10)))
        );
    }

    /// (b) The sliver predicate is strict at the boundary, and a zero-extent
    /// candidate never participates.
    #[test]
    fn sliver_predicate_is_strict_and_zero_extent_candidates_do_not_participate() {
        assert!(!shows_more_than_sliver(IRect::new(0, 0, 5, 10), 5));
        assert!(shows_more_than_sliver(IRect::new(0, 0, 6, 10), 5));
        // Zero-height overlap above the frame.
        assert_eq!(
            best_overlapping_display(IRect::new(0, 0, 10, 10), [(1, IRect::new(0, 10, 10, 20))]),
            None
        );
        // Zero-width overlap beside the frame.
        assert_eq!(
            best_overlapping_display(IRect::new(0, 0, 10, 10), [(1, IRect::new(10, 0, 20, 10))]),
            None
        );
    }

    /// (c) A frame with no positive intersection anywhere, and an empty
    /// candidate list, both answer `None`.
    #[test]
    fn a_frame_that_misses_every_display_has_no_attribution() {
        assert_eq!(
            best_overlapping_display(IRect::new(0, 0, 0, 0), [(1, IRect::new(0, 0, 10, 10))]),
            None
        );
        assert_eq!(
            best_overlapping_display(
                IRect::new(0, 0, 10, 10),
                std::iter::empty::<(CGDirectDisplayID, IRect)>()
            ),
            None
        );
    }

    /// (d) One axis may span the whole `i32` range without panicking or
    /// overflowing the area comparison.
    #[test]
    fn a_single_full_range_axis_does_not_overflow() {
        let full_width = IRect::new(i32::MIN, 0, i32::MAX, 1);
        assert_eq!(
            best_overlapping_display(full_width, [(7, full_width)]),
            Some((7, full_width))
        );
        let full_height = IRect::new(0, 0, 1, i32::MAX);
        assert_eq!(
            best_overlapping_display(full_height, [(9, full_height)]),
            Some((9, full_height))
        );
    }
}
