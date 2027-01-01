//! Shared engine-coordinate geometry values.

use crate::config::OffscreenCorner;

/// The offscreen (hidden) frame for a window of `window_size` anchored just
/// outside `corner` of `screen_bounds`.
pub fn calculate_offscreen_rect(
    window_size: Size,
    screen_bounds: Rect,
    corner: OffscreenCorner,
) -> Rect {
    let width = window_size.width;
    let height = window_size.height;
    match corner {
        OffscreenCorner::BottomRight => Rect::new(
            screen_bounds.origin.x + screen_bounds.size.width - 1.0,
            screen_bounds.origin.y + screen_bounds.size.height - 1.0,
            width,
            height,
        ),
        OffscreenCorner::BottomLeft => Rect::new(
            screen_bounds.origin.x - width + 1.0,
            screen_bounds.origin.y + screen_bounds.size.height - 1.0,
            width,
            height,
        ),
        OffscreenCorner::Right => Rect::new(
            screen_bounds.origin.x + screen_bounds.size.width - 1.0,
            screen_bounds.origin.y + screen_bounds.size.height / 2.0 - height / 2.0,
            width,
            height,
        ),
        OffscreenCorner::Left => Rect::new(
            screen_bounds.origin.x - width + 1.0,
            screen_bounds.origin.y + screen_bounds.size.height / 2.0 - height / 2.0,
            width,
            height,
        ),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Normalized binding size constraints reported in [`crate::WindowFacts`].
///
/// `None` means no known bound; for core layout calculations an unknown bound
/// is equivalent to unbounded. Whether the platform keeps measuring an
/// unknown bound is a platform concern and never enters core.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SizeConstraints {
    pub min: Option<Size>,
    pub max: Option<Size>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Point::new(x, y),
            size: Size::new(width, height),
        }
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.origin.x
            && point.x < self.origin.x + self.size.width
            && point.y >= self.origin.y
            && point.y < self.origin.y + self.size.height
    }

    /// Half-open containment with a half-point tolerance, which absorbs the
    /// AppKit/CoreGraphics rounding that separates a window frame from the
    /// container rectangle it should fill.
    pub fn contains_rect(&self, other: Rect) -> bool {
        const EPSILON: f64 = 0.5;
        other.origin.x >= self.origin.x - EPSILON
            && other.origin.y >= self.origin.y - EPSILON
            && other.origin.x + other.size.width <= self.origin.x + self.size.width + EPSILON
            && other.origin.y + other.size.height <= self.origin.y + self.size.height + EPSILON
    }

    /// The same rect scaled about its centre by `factor`. A factor outside
    /// `0.0..=1.0` clamps to that range, so a bad token can never flip or
    /// erase the rect.
    pub fn scaled_about_center(self, factor: f64) -> Rect {
        let factor = factor.clamp(0.0, 1.0);
        let width = self.size.width * factor;
        let height = self.size.height * factor;
        Rect::new(
            self.origin.x + (self.size.width - width) / 2.0,
            self.origin.y + (self.size.height - height) / 2.0,
            width,
            height,
        )
    }

    /// Whether the two rects share at least one pixel. Touching edges do not
    /// count: half-open containment means an edge at exactly the boundary is
    /// outside both, which is what visible-difference subtraction relies on.
    pub fn intersects(&self, other: Rect) -> bool {
        self.origin.x < other.origin.x + other.size.width
            && other.origin.x < self.origin.x + self.size.width
            && self.origin.y < other.origin.y + other.size.height
            && other.origin.y < self.origin.y + self.size.height
    }
}

#[cfg(test)]
mod tests {
    use super::{Point, Rect, Size};

    #[test]
    fn containment_absorbs_half_point_rounding() {
        let outer = Rect::new(0.0, 25.0, 1000.0, 775.0);
        assert!(outer.contains_rect(Rect::new(0.4, 25.4, 999.2, 774.2)));
        assert!(!outer.contains_rect(Rect::new(0.0, 25.0, 1001.0, 775.0)));
    }

    #[test]
    fn rect_is_composed_from_origin_and_size() {
        assert_eq!(
            Rect::new(10.0, 20.0, 300.0, 400.0),
            Rect {
                origin: Point::new(10.0, 20.0),
                size: Size::new(300.0, 400.0),
            }
        );
    }
}
