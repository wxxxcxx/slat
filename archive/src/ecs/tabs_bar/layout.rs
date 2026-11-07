//! Pure layout for one Column Tabs bar: an icon stack along the bar's own axis.
//!
//! A `left`/`right` bar is a narrow vertical band inside its column's content
//! edge, so its icons flow top to bottom. A `top`/`bottom` bar is a short
//! horizontal band, so the same icons flow left to right. Both cases are the same
//! arithmetic on one flow axis; [`BarOrientation`] is the only thing that decides
//! which axis that is.
//!
//! The bar plate is sized from its content: every icon gets one square clickable
//! cell (`icon_size + 2 * icon_padding`), with `icon_spacing` between cells and
//! `bar_padding` around the whole icon band. A group that fits is centered on
//! the flow axis; when the cells overflow, the bar scrolls its own band instead
//! of selecting another item.
//!
//! [`BarStack`] is the one owner of that arithmetic: drawing, tooltip rectangles
//! and click hit-testing all read it, so the three cannot disagree about where an
//! icon is. Nothing here touches `AppKit`: the surface converts these rectangles
//! into panel coordinates and the click path turns an index back into an item
//! identity.

use crate::config::column_tabs::TabsBarPosition;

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

    /// The same rectangle in a bar's own local space, whose origin is `(0, 0)`.
    #[cfg(test)]
    pub(crate) fn local(self) -> Self {
        Self::new(0.0, 0.0, self.width, self.height)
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

/// Which way a bar's icons flow.
///
/// The orientation is the bar's own side, not the column's: a `left`/`right` bar
/// follows the column's height and stacks icons vertically, while a
/// `top`/`bottom` bar follows the column's width and stacks them horizontally.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarOrientation {
    /// A `left`/`right` bar: cells flow down the y axis.
    Vertical,
    /// A `top`/`bottom` bar: cells flow across the x axis.
    Horizontal,
}

impl BarOrientation {
    /// The orientation a configured side produces.
    pub(crate) const fn from_position(position: TabsBarPosition) -> Self {
        if position.is_vertical() {
            Self::Vertical
        } else {
            Self::Horizontal
        }
    }

    /// Whether the flow axis is y.
    pub(crate) const fn is_vertical(self) -> bool {
        matches!(self, Self::Vertical)
    }
}

/// One column's icon band: square cells along one flow axis, a scroll offset, and
/// hit testing that agrees with what is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarStack {
    /// The visible band, in bar-local coordinates.
    viewport: BarRect,
    /// Which axis the cells flow along.
    orientation: BarOrientation,
    /// How many items the column holds.
    count: usize,
    /// Gap between two adjacent cells, along the flow axis.
    spacing: f64,
    /// The requested scroll offset; [`Self::clamped_scroll`] is the one drawn.
    requested_scroll: f64,
}

impl BarStack {
    pub(crate) fn new(
        viewport: BarRect,
        orientation: BarOrientation,
        count: usize,
        spacing: f64,
        requested_scroll: f64,
    ) -> Self {
        Self {
            viewport,
            orientation,
            count,
            spacing,
            requested_scroll,
        }
    }

    /// The bar's length along the flow axis: its height for a vertical bar and
    /// its width for a horizontal one.
    fn flow_length(&self) -> f64 {
        if self.orientation.is_vertical() {
            self.viewport.height
        } else {
            self.viewport.width
        }
        .max(0.0)
    }

    /// The clickable cell's edge, which is the icon band's cross-axis extent.
    fn cross_length(&self) -> f64 {
        if self.orientation.is_vertical() {
            self.viewport.width
        } else {
            self.viewport.height
        }
        .max(0.0)
    }

    /// The gap between two cells, ignoring a negative or non-finite value.
    fn gap(&self) -> f64 {
        if self.spacing.is_finite() {
            self.spacing.max(0.0)
        } else {
            0.0
        }
    }

    /// One cell's edge length. A cell spans the bar's whole thickness, so icons
    /// line up on the bar's centre line and a thicker bar gives larger cells.
    pub(crate) fn cell_size(&self) -> f64 {
        self.cross_length()
    }

    /// The full length of the icon band, visible or not, including the gaps
    /// between cells.
    pub(crate) fn stack_length(&self) -> f64 {
        let cell = self.cell_size();
        if self.count == 0 || cell <= 0.0 {
            return 0.0;
        }
        #[allow(
            clippy::cast_precision_loss,
            reason = "the item count per column is far below f64's exact integer range"
        )]
        let count = self.count as f64;
        let gaps = (count - 1.0) * self.gap();
        cell * count + gaps
    }

    /// Where the icon group starts on the flow axis, in bar-local coordinates.
    ///
    /// A group that fits is centered, so the blank space at both ends is equal. A
    /// group that overflows starts at the bar's own start and is carried by
    /// [`Self::clamped_scroll`]; centering it would hide reachable cells behind an
    /// impossible negative scroll.
    fn stack_start(&self) -> f64 {
        let stack = self.stack_length();
        let flow = self.flow_length();
        if stack < flow && stack.is_finite() && flow.is_finite() {
            (flow - stack) / 2.0
        } else {
            0.0
        }
    }

    /// The largest scroll offset that still shows the band's last cell.
    pub(crate) fn max_scroll(&self) -> f64 {
        let stack = self.stack_length();
        let flow = self.flow_length();
        if !stack.is_finite() || !flow.is_finite() {
            return 0.0;
        }
        (stack - flow).max(0.0)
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
    /// drawing loop nor the tooltip loop can paint an icon outside the bar. The
    /// returned rectangles always span the bar across the flow axis, so a cell is
    /// exactly as wide as a vertical bar and as tall as a horizontal one.
    pub(crate) fn visible_slots(&self) -> Vec<(usize, BarRect)> {
        let cell = self.cell_size();
        let flow = self.flow_length();
        if cell <= 0.0 || self.count == 0 || !flow.is_finite() {
            return Vec::new();
        }
        let scroll = self.clamped_scroll();
        let start = self.stack_start();
        let step = cell + self.gap();
        let cross = self.cross_length();
        let mut slots = Vec::new();
        for index in 0..self.count {
            #[allow(
                clippy::cast_precision_loss,
                reason = "the item count per column is far below f64's exact integer range"
            )]
            let position = start + index as f64 * step - scroll;
            if position + cell <= 0.0 || position >= flow {
                continue;
            }
            slots.push((index, self.cell_rect(position, cell, cross)));
        }
        slots
    }

    /// Whether one item's cell is currently drawn inside the bar.
    ///
    /// This is the validity test a hover or pressed index is checked against
    /// after a scroll or a plan replacement: an index that is no longer drawn
    /// cannot keep a highlight, because the pointer would be over a card the
    /// bar does not show.
    pub(crate) fn contains_visible(&self, index: usize) -> bool {
        self.visible_slots()
            .iter()
            .any(|(candidate, _)| *candidate == index)
    }

    /// The rectangle of the cell starting at `position` on the flow axis.
    fn cell_rect(&self, position: f64, cell: f64, cross: f64) -> BarRect {
        if self.orientation.is_vertical() {
            BarRect::new(self.viewport.x, self.viewport.y + position, cross, cell)
        } else {
            BarRect::new(self.viewport.x + position, self.viewport.y, cell, cross)
        }
    }

    /// The index of the icon under a bar-local flow coordinate, if any.
    ///
    /// `local` is the pointer's y for a vertical bar and its x for a horizontal
    /// one. The hit test reads the same scroll offset, cell size and spacing the
    /// drawing does, so a click after a scroll lands on the icon the user actually
    /// sees. A coordinate past the last cell is empty bar, not the last item, and a
    /// cell that is scrolled out of the band is nobody's click.
    pub(crate) fn slot_at(&self, local: f64) -> Option<usize> {
        let cell = self.cell_size();
        let flow = self.flow_length();
        let flow_origin = if self.orientation.is_vertical() {
            self.viewport.y
        } else {
            self.viewport.x
        };
        let local = local - flow_origin;
        if cell <= 0.0 || self.count == 0 || !local.is_finite() || local < 0.0 || local > flow {
            return None;
        }
        let start = self.stack_start();
        let scroll = self.clamped_scroll();
        let stack_end = start + self.stack_length() - scroll;
        if local < start || local >= stack_end {
            return None;
        }
        let content = local - start + scroll;
        let step = cell + self.gap();
        if step <= 0.0 {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the value is non-negative and the index is bounds-checked next"
        )]
        let index = (content / step).floor() as usize;
        if index >= self.count {
            return None;
        }
        // A gap between two cells belongs to neither of them.
        #[allow(
            clippy::cast_precision_loss,
            reason = "the index is below the column's item count, far under f64's exact range"
        )]
        let within = content - (index as f64) * step;
        if within > cell {
            return None;
        }
        Some(index)
    }
}

/// The largest scroll offset a bar of this size allows for `count` icons.
///
/// The planner clamps the stored offset with this before publishing a plan, so a
/// plan that loses items narrows an old offset instead of drawing a blank band.
pub(crate) fn stack_scroll_limit(
    bar: BarRect,
    orientation: BarOrientation,
    spacing: f64,
    count: usize,
    bar_padding: f64,
) -> f64 {
    let padding = bar_padding.max(0.0);
    let inner = BarRect::new(
        padding,
        padding,
        (bar.width - 2.0 * padding).max(0.0),
        (bar.height - 2.0 * padding).max(0.0),
    );
    BarStack::new(inner, orientation, count, spacing, 0.0).max_scroll()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 28pt thick, 400pt long vertical bar: 14 cells fit, each 28pt.
    fn bar() -> BarRect {
        BarRect::new(0.0, 0.0, 28.0, 400.0)
    }

    /// The same bar rotated: 28pt thick, 400pt long, icons flowing across x.
    fn horizontal_bar() -> BarRect {
        BarRect::new(0.0, 0.0, 400.0, 28.0)
    }

    fn stack(count: usize, scroll: f64) -> BarStack {
        BarStack::new(bar().local(), BarOrientation::Vertical, count, 0.0, scroll)
    }

    fn horizontal(count: usize, scroll: f64) -> BarStack {
        BarStack::new(
            horizontal_bar().local(),
            BarOrientation::Horizontal,
            count,
            0.0,
            scroll,
        )
    }

    #[test]
    fn a_vertical_bar_stacks_square_cells_down_the_y_axis() {
        let slots = stack(3, 0.0).visible_slots();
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
    fn a_horizontal_bar_stacks_square_cells_across_the_x_axis() {
        let slots = horizontal(3, 0.0).visible_slots();
        assert_eq!(slots.len(), 3);
        for (_, slot) in &slots {
            assert!((slot.width - 28.0).abs() < f64::EPSILON);
            assert!((slot.height - 28.0).abs() < f64::EPSILON);
            assert!((slot.y - 0.0).abs() < f64::EPSILON);
        }
        assert!((slots[0].1.x - 158.0).abs() < f64::EPSILON);
        assert!((slots[1].1.x - 186.0).abs() < f64::EPSILON);
        assert!((slots[2].1.x - 214.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_group_that_fits_is_centered_on_its_flow_axis() {
        const FLOW: f64 = 400.0;
        for (slots, vertical) in [
            (stack(2, 0.0).visible_slots(), true),
            (horizontal(2, 0.0).visible_slots(), false),
        ] {
            let (start, end) = if vertical {
                let first = slots.first().expect("first icon").1;
                let last = slots.last().expect("last icon").1;
                (first.y, last.y + last.height)
            } else {
                let first = slots.first().expect("first icon").1;
                let last = slots.last().expect("last icon").1;
                (first.x, last.x + last.width)
            };
            assert!((start - (FLOW - end)).abs() < f64::EPSILON, "{slots:?}");
            assert!((start - 172.0).abs() < f64::EPSILON, "{slots:?}");
        }
    }

    #[test]
    fn spacing_separates_cells_along_the_flow_axis_only() {
        let spaced = BarStack::new(bar().local(), BarOrientation::Vertical, 3, 4.0, 0.0);
        assert!((spaced.stack_length() - (3.0 * 28.0 + 2.0 * 4.0)).abs() < f64::EPSILON);
        let slots = spaced.visible_slots();
        assert!((slots[1].1.y - slots[0].1.y - 32.0).abs() < f64::EPSILON);
        for (_, slot) in &slots {
            assert!(
                (slot.width - 28.0).abs() < f64::EPSILON,
                "spacing never widens a cell"
            );
        }
        // The gap between two cells belongs to neither of them.
        let gap = slots[0].1.y + 28.0 + 2.0;
        assert_eq!(spaced.slot_at(gap), None);
        assert_eq!(spaced.slot_at(gap + 2.0), Some(1));
    }

    #[test]
    fn a_stack_that_fits_never_scrolls() {
        let stack = stack(5, 120.0);
        assert!((stack.stack_length() - 140.0).abs() < f64::EPSILON);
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
        for overflowing in [stack(20, 1_000.0), horizontal(20, 1_000.0)] {
            assert!((overflowing.stack_length() - 560.0).abs() < f64::EPSILON);
            assert!((overflowing.max_scroll() - 160.0).abs() < f64::EPSILON);
            assert!((overflowing.clamped_scroll() - 160.0).abs() < f64::EPSILON);
            assert!(
                (overflowing.visible_slots()[0].1.y - 0.0).abs() < f64::EPSILON
                    || (overflowing.visible_slots()[0].1.x - 0.0).abs() < f64::EPSILON,
                "an overflowing group starts at the bar's own start"
            );
        }
        assert!(
            (stack_scroll_limit(bar(), BarOrientation::Vertical, 0.0, 20, 0.0) - 160.0).abs()
                < f64::EPSILON,
            "the planner and the drawing read one limit"
        );
        assert!(
            (stack_scroll_limit(horizontal_bar(), BarOrientation::Horizontal, 0.0, 20, 0.0)
                - 160.0)
                .abs()
                < f64::EPSILON,
            "the horizontal limit is the same arithmetic on x"
        );
        // A negative request is clamped to the start of the band.
        assert!((stack(20, -50.0).clamped_scroll() - 0.0).abs() < f64::EPSILON);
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

    #[test]
    fn a_scrolled_band_draws_only_the_cells_inside_the_bar() {
        for (slots, vertical) in [
            (stack(20, 100.0).visible_slots(), true),
            (horizontal(20, 100.0).visible_slots(), false),
        ] {
            // Scroll 100 with 28pt cells: cell 3 starts at 84-100 = -16 and is still
            // partly visible; the bottom cell 19 ends at 560-100 = 460, past 400.
            assert_eq!(slots.first().map(|(index, _)| *index), Some(3));
            assert_eq!(slots.last().map(|(index, _)| *index), Some(17));
            for (_, slot) in &slots {
                let (start, end) = if vertical {
                    (slot.y, slot.y + slot.height)
                } else {
                    (slot.x, slot.x + slot.width)
                };
                assert!(end > 0.0, "no cell is drawn outside the bar");
                assert!(start < 400.0, "no cell is drawn past the bar");
            }
        }
    }

    #[test]
    fn a_click_maps_to_the_icon_drawn_under_it_on_either_axis() {
        let vertical = stack(3, 0.0);
        assert_eq!(vertical.slot_at(158.0), Some(0));
        assert_eq!(vertical.slot_at(185.9), Some(0));
        assert_eq!(vertical.slot_at(186.0), Some(1));
        assert_eq!(vertical.slot_at(214.0), Some(2));
        assert_eq!(
            vertical.slot_at(242.0),
            None,
            "below the last icon is empty bar"
        );
        assert_eq!(
            vertical.slot_at(157.9),
            None,
            "above the centered group is empty bar"
        );
        assert_eq!(vertical.slot_at(-1.0), None);
        assert_eq!(vertical.slot_at(400.1), None);

        let across = horizontal(3, 0.0);
        assert_eq!(across.slot_at(158.0), Some(0));
        assert_eq!(across.slot_at(186.0), Some(1));
        assert_eq!(across.slot_at(241.9), Some(2));
        assert_eq!(across.slot_at(242.0), None);
        assert_eq!(across.slot_at(157.9), None);
    }

    #[test]
    fn a_click_after_a_scroll_uses_the_scrolled_position() {
        for stack in [stack(20, 100.0), horizontal(20, 100.0)] {
            // Cell 3 is drawn from -16 to 12; a click at 5 is inside it.
            assert_eq!(stack.slot_at(5.0), Some(3));
            // Cell 4 is drawn from 12 to 40.
            assert_eq!(stack.slot_at(12.0), Some(4));
            // Cell 0 is scrolled out of the band and can no longer be clicked.
            assert_ne!(stack.slot_at(1.0), Some(0));
        }
    }

    #[test]
    fn too_many_icons_never_make_a_click_select_an_invisible_one() {
        for stack in [stack(100, 0.0), horizontal(100, 0.0)] {
            for flow in [0.0, 27.0, 200.0, 399.0] {
                let index = stack.slot_at(flow).expect("every visible cell answers");
                let drawn = stack
                    .visible_slots()
                    .iter()
                    .any(|(candidate, _)| *candidate == index);
                assert!(drawn, "a click at {flow} selected an undrawn icon {index}");
            }
            assert_eq!(stack.slot_at(1_000.0), None);
        }
    }

    #[test]
    fn an_empty_or_degenerate_bar_has_no_slots() {
        assert!(stack(0, 0.0).visible_slots().is_empty());
        assert_eq!(stack(0, 0.0).slot_at(0.0), None);
        let flat = BarStack::new(
            BarRect::new(0.0, 0.0, 0.0, 400.0),
            BarOrientation::Vertical,
            3,
            0.0,
            0.0,
        );
        assert!(flat.visible_slots().is_empty());
        assert_eq!(flat.slot_at(0.0), None);
        let empty_across = BarStack::new(
            BarRect::new(0.0, 0.0, 400.0, 0.0),
            BarOrientation::Horizontal,
            3,
            0.0,
            0.0,
        );
        assert!(empty_across.visible_slots().is_empty());
    }

    #[test]
    fn a_gap_that_swallows_the_band_still_answers_a_bounded_hit_test() {
        let crowded = BarStack::new(bar().local(), BarOrientation::Vertical, 4, 400.0, 0.0);
        assert_eq!(crowded.slot_at(10.0), Some(0));
        assert_eq!(crowded.slot_at(200.0), None, "a gap is nobody's click");
        assert_eq!(crowded.slot_at(1_000.0), None);
    }

    #[test]
    fn a_bar_rect_maps_to_its_own_local_space() {
        let global = BarRect::new(120.0, 340.0, 28.0, 400.0);
        assert_eq!(global.local(), BarRect::new(0.0, 0.0, 28.0, 400.0));
        assert!(global.is_drawable());
        assert!(!BarRect::new(0.0, 0.0, 0.0, 10.0).is_drawable());
        assert_eq!(
            BarOrientation::from_position(TabsBarPosition::Left),
            BarOrientation::Vertical
        );
        assert_eq!(
            BarOrientation::from_position(TabsBarPosition::Bottom),
            BarOrientation::Horizontal
        );
    }
}
