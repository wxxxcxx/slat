//! Pure layout for one Column Tabs bar: equal icon slots and hit testing.
//!
//! The bar is exactly as wide as its column, so every item gets an equal share
//! of that width. Nothing here touches `AppKit`: the surface converts these
//! rectangles into panel coordinates and the click path turns an index back into
//! an item identity.

/// A rectangle in global slot points (the same space window frames use).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BarRect {
    /// Left edge.
    pub x: f64,
    /// Top edge, in the flipped (y-down) space the bar draws in.
    pub y: f64,
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
}

impl BarRect {
    /// Builds a rectangle from its top-left corner and size.
    pub(crate) const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether the rectangle has a positive, finite extent.
    pub(crate) fn is_drawable(self) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
    }
}

/// The width one item gets when `count` items share `width` points.
///
/// Integer division is avoided on purpose: points are fractional in `AppKit`, and
/// rounding each slot independently would leave a gap at the right edge.
pub(crate) fn slot_width(width: f64, count: usize) -> f64 {
    if count == 0 || !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    // `count` is a small in-memory item count; the cast cannot lose a value that
    // a point coordinate could express.
    #[allow(
        clippy::cast_precision_loss,
        reason = "the item count per column is far below f64's exact integer range"
    )]
    let slots = count as f64;
    width / slots
}

/// Each item's slot rectangle, left to right, in the order the items are drawn.
pub(crate) fn icon_slots(bar: BarRect, count: usize) -> Vec<BarRect> {
    let width = slot_width(bar.width, count);
    if count == 0 || width <= 0.0 {
        return Vec::new();
    }
    let mut slots = Vec::with_capacity(count);
    let mut x = bar.x;
    for _ in 0..count {
        slots.push(BarRect {
            x,
            y: bar.y,
            width,
            height: bar.height,
        });
        x += width;
    }
    slots
}

/// The index of the item under a bar-local x coordinate, if any.
///
/// A local coordinate is relative to the bar's own left edge, which is what an
/// `AppKit` view covering exactly the bar reports. Positions at or past the last
/// slot's start still answer the last item, so a one-point rounding difference
/// cannot turn a click on the rightmost icon into a no-op.
pub(crate) fn slot_at(local_x: f64, bar: BarRect, count: usize) -> Option<usize> {
    if count == 0 || !local_x.is_finite() {
        return None;
    }
    let width = slot_width(bar.width, count);
    if width <= 0.0 {
        return None;
    }
    if local_x < 0.0 || local_x > bar.width {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is clamped into the bar's own non-negative extent"
    )]
    let index = (local_x / width).floor() as usize;
    Some(index.min(count - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> BarRect {
        BarRect::new(100.0, 200.0, 400.0, 28.0)
    }

    #[test]
    fn every_item_gets_an_equal_share_of_the_whole_column_width() {
        let slots = icon_slots(bar(), 4);
        assert_eq!(slots.len(), 4);
        for slot in &slots {
            assert!((slot.width - 100.0).abs() < f64::EPSILON);
            assert!((slot.height - 28.0).abs() < f64::EPSILON);
            assert!((slot.y - 200.0).abs() < f64::EPSILON);
        }
        assert!((slots[0].x - 100.0).abs() < f64::EPSILON);
        assert!((slots[3].x - 400.0).abs() < f64::EPSILON);
        // The slots tile the bar exactly: no gap, no overlap, no overflow.
        let last = slots.last().expect("four slots");
        assert!((last.x + last.width - (bar().x + bar().width)).abs() < f64::EPSILON);
        for pair in slots.windows(2) {
            assert!((pair[0].x + pair[0].width - pair[1].x).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn a_third_of_a_bar_that_does_not_divide_evenly_still_tiles() {
        let slots = icon_slots(BarRect::new(0.0, 0.0, 100.0, 20.0), 3);
        assert!((slots[0].width - 100.0 / 3.0).abs() < f64::EPSILON);
        let last = slots.last().expect("three slots");
        assert!((last.x + last.width - 100.0).abs() < 1e-9);
    }

    #[test]
    fn an_empty_or_degenerate_bar_has_no_slots() {
        assert!(icon_slots(bar(), 0).is_empty());
        assert!(icon_slots(BarRect::new(0.0, 0.0, 0.0, 28.0), 3).is_empty());
        assert_eq!(slot_at(0.0, BarRect::new(0.0, 0.0, 0.0, 28.0), 3), None);
    }

    #[test]
    fn a_click_maps_to_the_item_drawn_under_it() {
        let bar = bar();
        let width = slot_width(bar.width, 4);
        let mut local = width / 2.0;
        for index in 0..4 {
            assert_eq!(
                slot_at(local, bar, 4),
                Some(index),
                "centre of slot {index}"
            );
            local += width;
        }
        // Edges belong to the slot they start.
        assert_eq!(slot_at(0.0, bar, 4), Some(0));
        assert_eq!(slot_at(width, bar, 4), Some(1));
        // Past the bar, or before it, is nobody's click.
        assert_eq!(slot_at(-1.0, bar, 4), None);
        assert_eq!(slot_at(bar.width + 1.0, bar, 4), None);
        // A rounding difference at the right edge still answers the last item.
        assert_eq!(slot_at(bar.width, bar, 4), Some(3));
    }

    #[test]
    fn a_click_on_one_column_never_maps_to_another_columns_bar() {
        let left = BarRect::new(0.0, 500.0, 400.0, 28.0);
        let right = BarRect::new(400.0, 500.0, 600.0, 28.0);
        // A click one point inside the right bar is local x = 1 for that bar.
        assert_eq!(slot_at(1.0, right, 2), Some(0));
        // The same global click point is outside the left bar's own frame, so a
        // bar only ever answers for its own column.
        assert_eq!(slot_at(401.0, left, 2), None);
    }
}
