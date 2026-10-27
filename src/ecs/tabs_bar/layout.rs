//! Pure layout for one Column Tabs bar: a vertical icon stack and hit testing.
//!
//! The bar is a narrow vertical band beside its column's window content, so the
//! icons are stacked top to bottom and each one gets a cell as wide as the bar.
//! A group that fits is centered vertically; when it is taller than the bar, the
//! bar scrolls its own band instead of selecting another item.
//!
//! [`BarStack`] is the one owner of that arithmetic: drawing, tooltip rectangles
//! and click hit-testing all read it, so the three cannot disagree about where an
//! icon is. Nothing here touches `AppKit`: the surface converts these rectangles
//! into panel coordinates and the click path turns an index back into an item
//! identity.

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

    /// The same rectangle in a bar's own local space, whose origin is `(0, 0)`.
    pub(crate) fn local(self) -> Self {
        Self::new(0.0, 0.0, self.width, self.height)
    }
}

/// One column's vertical icon band: square cells, a scroll offset, and hit
/// testing that agrees with what is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarStack {
    /// The visible band, in bar-local coordinates.
    viewport: BarRect,
    /// How many items the column holds.
    count: usize,
    /// The requested scroll offset; [`Self::clamped_scroll`] is the one drawn.
    requested_scroll: f64,
}

impl BarStack {
    pub(crate) fn new(viewport: BarRect, count: usize, requested_scroll: f64) -> Self {
        Self {
            viewport,
            count,
            requested_scroll,
        }
    }

    /// One cell's edge length. A cell is as wide as the bar, so icons line up in
    /// a single column and a wider bar gives taller cells.
    pub(crate) fn slot_height(&self) -> f64 {
        if self.viewport.width.is_finite() && self.viewport.width > 0.0 {
            self.viewport.width
        } else {
            0.0
        }
    }

    /// The full height of the icon band, visible or not.
    pub(crate) fn stack_height(&self) -> f64 {
        let slot = self.slot_height();
        if self.count == 0 {
            return 0.0;
        }
        #[allow(
            clippy::cast_precision_loss,
            reason = "the item count per column is far below f64's exact integer range"
        )]
        let count = self.count as f64;
        slot * count
    }

    /// The top edge of the icon group in bar-local coordinates.
    ///
    /// A group that fits is centered in the full bar height, so the blank space
    /// above and below it is equal. A group that overflows starts at the bar's
    /// top edge and is carried by [`Self::clamped_scroll`]; centering it would
    /// hide reachable cells behind an impossible negative scroll.
    fn stack_top(&self) -> f64 {
        let stack = self.stack_height();
        if stack < self.viewport.height && stack.is_finite() && self.viewport.height.is_finite() {
            (self.viewport.height - stack) / 2.0
        } else {
            0.0
        }
    }

    /// The largest scroll offset that still shows the band's bottom edge.
    pub(crate) fn max_scroll(&self) -> f64 {
        let stack = self.stack_height();
        if !stack.is_finite() || !self.viewport.height.is_finite() {
            return 0.0;
        }
        (stack - self.viewport.height).max(0.0)
    }

    /// The scroll offset the band is drawn at: the request, clamped into range.
    pub(crate) fn clamped_scroll(&self) -> f64 {
        if !self.requested_scroll.is_finite() {
            return 0.0;
        }
        self.requested_scroll.clamp(0.0, self.max_scroll())
    }

    /// Every cell that is at least partly visible, in draw order.
    ///
    /// A cell that is scrolled out of the band is not returned, so neither the
    /// drawing loop nor the tooltip loop can paint an icon outside the bar.
    pub(crate) fn visible_slots(&self) -> Vec<(usize, BarRect)> {
        let slot = self.slot_height();
        if slot <= 0.0 || self.count == 0 || !self.viewport.height.is_finite() {
            return Vec::new();
        }
        let scroll = self.clamped_scroll();
        let stack_top = self.stack_top();
        let mut slots = Vec::new();
        for index in 0..self.count {
            #[allow(
                clippy::cast_precision_loss,
                reason = "the item count per column is far below f64's exact integer range"
            )]
            let top = stack_top + index as f64 * slot - scroll;
            let bottom = top + slot;
            if bottom <= 0.0 || top >= self.viewport.height {
                continue;
            }
            slots.push((
                index,
                BarRect::new(
                    self.viewport.x,
                    self.viewport.y + top,
                    self.viewport.width,
                    slot,
                ),
            ));
        }
        slots
    }

    /// The index of the icon under a bar-local y coordinate, if any.
    ///
    /// The hit test reads the same scroll offset and cell size the drawing does,
    /// so a click after a scroll lands on the icon the user actually sees. A y
    /// below the last cell is empty bar, not the last item, and a cell that is
    /// scrolled out of the band is nobody's click.
    pub(crate) fn slot_at(&self, local_y: f64) -> Option<usize> {
        let slot = self.slot_height();
        if slot <= 0.0
            || self.count == 0
            || !local_y.is_finite()
            || local_y < 0.0
            || local_y > self.viewport.height
        {
            return None;
        }
        let stack_top = self.stack_top();
        let scroll = self.clamped_scroll();
        let stack_bottom = stack_top + self.stack_height() - scroll;
        if local_y < stack_top || local_y >= stack_bottom {
            return None;
        }
        let content_y = local_y - stack_top + scroll;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the value is non-negative and the index is bounds-checked next"
        )]
        let index = (content_y / slot).floor() as usize;
        (index < self.count).then_some(index)
    }
}

/// The largest scroll offset a bar of this size allows for `count` icons.
///
/// The planner clamps the stored offset with this before publishing a plan, so a
/// plan that loses items narrows an old offset instead of drawing a blank band.
pub(crate) fn stack_scroll_limit(bar_width: f64, bar_height: f64, count: usize) -> f64 {
    BarStack::new(BarRect::new(0.0, 0.0, bar_width, bar_height), count, 0.0).max_scroll()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 28pt wide, 400pt tall bar: 14 cells fit, and the cells are 28pt tall.
    fn bar() -> BarRect {
        BarRect::new(0.0, 0.0, 28.0, 400.0)
    }

    fn stack(count: usize, scroll: f64) -> BarStack {
        BarStack::new(bar().local(), count, scroll)
    }

    #[test]
    fn every_icon_gets_a_square_cell_as_wide_as_the_bar() {
        let stack = stack(3, 0.0);
        let slots = stack.visible_slots();
        assert_eq!(slots.len(), 3);
        for (_, slot) in &slots {
            assert!((slot.width - 28.0).abs() < f64::EPSILON);
            assert!((slot.height - 28.0).abs() < f64::EPSILON);
            assert!((slot.x - 0.0).abs() < f64::EPSILON);
        }
        assert!((slots[0].1.y - 158.0).abs() < f64::EPSILON);
        assert!((slots[1].1.y - 186.0).abs() < f64::EPSILON);
        assert!((slots[2].1.y - 214.0).abs() < f64::EPSILON);
    }

    #[test]
    fn an_even_group_is_vertically_centered() {
        let slots = stack(2, 0.0).visible_slots();
        let first = slots.first().expect("first icon").1;
        let last = slots.last().expect("last icon").1;
        let top_gap = first.y;
        let bottom_gap = 400.0 - (last.y + last.height);
        assert!((top_gap - bottom_gap).abs() < f64::EPSILON);
        assert!((top_gap - 172.0).abs() < f64::EPSILON);
    }

    #[test]
    fn an_odd_group_is_vertically_centered() {
        let slots = stack(3, 0.0).visible_slots();
        let first = slots.first().expect("first icon").1;
        let last = slots.last().expect("last icon").1;
        let top_gap = first.y;
        let bottom_gap = 400.0 - (last.y + last.height);
        assert!((top_gap - bottom_gap).abs() < f64::EPSILON);
        assert!((top_gap - 158.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_stack_that_fits_never_scrolls() {
        let stack = stack(5, 120.0);
        assert!((stack.stack_height() - 140.0).abs() < f64::EPSILON);
        assert!((stack.max_scroll() - 0.0).abs() < f64::EPSILON);
        assert!((stack.clamped_scroll() - 0.0).abs() < f64::EPSILON);
        assert_eq!(
            stack.visible_slots().len(),
            5,
            "a request past the range is clamped, not honoured"
        );
    }

    #[test]
    fn an_overflowing_stack_scrolls_and_clamps_its_offset() {
        // 20 cells of 28pt = 560pt of band in a 400pt bar: 160pt of scroll.
        let overflowing = stack(20, 1_000.0);
        assert!((overflowing.stack_height() - 560.0).abs() < f64::EPSILON);
        assert!((overflowing.max_scroll() - 160.0).abs() < f64::EPSILON);
        assert!((overflowing.clamped_scroll() - 160.0).abs() < f64::EPSILON);
        assert!(
            (stack_scroll_limit(28.0, 400.0, 20) - overflowing.max_scroll()).abs() < f64::EPSILON,
            "the planner and the drawing read one limit"
        );
        // A negative request is clamped to the top of the band.
        assert!((stack_with(-50.0).clamped_scroll() - 0.0).abs() < f64::EPSILON);
        assert!(
            (stack(20, 0.0).visible_slots()[0].1.y - 0.0).abs() < f64::EPSILON,
            "an overflowing group starts at the top instead of being centered"
        );
    }

    #[test]
    fn reducing_an_overflowing_group_to_a_fitting_one_clears_scroll_and_recenters() {
        let overflowing = stack(20, 160.0);
        assert!((overflowing.clamped_scroll() - 160.0).abs() < f64::EPSILON);
        let fitting = stack(2, 160.0);
        assert!((fitting.max_scroll() - 0.0).abs() < f64::EPSILON);
        assert!((fitting.clamped_scroll() - 0.0).abs() < f64::EPSILON);
        assert!((fitting.visible_slots()[0].1.y - 172.0).abs() < f64::EPSILON);
    }

    fn stack_with(scroll: f64) -> BarStack {
        stack(20, scroll)
    }

    #[test]
    fn a_scrolled_band_draws_only_the_cells_inside_the_bar() {
        let stack = stack(20, 100.0);
        let slots = stack.visible_slots();
        // Scroll 100 with 28pt cells: cell 3 starts at 84-100 = -16 and is still
        // partly visible; the bottom cell 19 ends at 560-100 = 460, past 400.
        assert_eq!(slots.first().map(|(index, _)| *index), Some(3));
        assert_eq!(slots.last().map(|(index, _)| *index), Some(17));
        for (_, slot) in &slots {
            assert!(slot.y + slot.height > 0.0, "no cell is drawn above the bar");
            assert!(slot.y < 400.0, "no cell is drawn below the bar");
        }
    }

    #[test]
    fn a_click_maps_to_the_icon_drawn_under_it() {
        let stack = stack(3, 0.0);
        assert_eq!(stack.slot_at(158.0), Some(0));
        assert_eq!(stack.slot_at(185.9), Some(0));
        assert_eq!(stack.slot_at(186.0), Some(1));
        assert_eq!(stack.slot_at(214.0), Some(2));
        assert_eq!(stack.slot_at(241.9), Some(2));
        assert_eq!(
            stack.slot_at(242.0),
            None,
            "below the last icon is empty bar"
        );
        assert_eq!(
            stack.slot_at(157.9),
            None,
            "above the centered group is empty bar"
        );
        assert_eq!(stack.slot_at(-1.0), None);
        assert_eq!(stack.slot_at(400.1), None);
    }

    #[test]
    fn a_click_after_a_scroll_uses_the_scrolled_position() {
        let stack = stack(20, 100.0);
        // Cell 3 is drawn from -16 to 12; a click at y = 5 is inside it.
        assert_eq!(stack.slot_at(5.0), Some(3));
        // Cell 4 is drawn from 12 to 40.
        assert_eq!(stack.slot_at(12.0), Some(4));
        // Cell 0 is scrolled out of the band and can no longer be clicked.
        assert_ne!(stack.slot_at(1.0), Some(0));
    }

    #[test]
    fn too_many_icons_never_make_a_click_select_an_invisible_one() {
        let stack = stack(100, 0.0);
        for y in [0.0, 27.0, 200.0, 399.0] {
            let index = stack.slot_at(y).expect("every visible cell answers");
            let drawn = stack
                .visible_slots()
                .iter()
                .any(|(candidate, _)| *candidate == index);
            assert!(drawn, "a click at {y} selected an undrawn icon {index}");
        }
        // Far below the short bar's band there is no icon at all.
        assert_eq!(stack.slot_at(1_000.0), None);
    }

    #[test]
    fn an_empty_or_degenerate_bar_has_no_slots() {
        assert!(stack(0, 0.0).visible_slots().is_empty());
        assert_eq!(stack(0, 0.0).slot_at(0.0), None);
        let flat = BarStack::new(BarRect::new(0.0, 0.0, 0.0, 400.0), 3, 0.0);
        assert!(flat.visible_slots().is_empty());
        assert_eq!(flat.slot_at(0.0), None);
        assert!(stack(3, 0.0).visible_slots().len() == 3);
    }

    #[test]
    fn a_bar_rect_maps_to_its_own_local_space() {
        let global = BarRect::new(120.0, 340.0, 28.0, 400.0);
        assert_eq!(global.local(), BarRect::new(0.0, 0.0, 28.0, 400.0));
        assert!(global.is_drawable());
        assert!(!BarRect::new(0.0, 0.0, 0.0, 10.0).is_drawable());
    }
}
