//! The two geometry spaces a window has, and the only conversions between them.
//!
//! A window's geometry exists twice:
//!
//! * **Native** — what the OS holds and the window server reports: the real
//!   outer rectangle.
//! * **Padded** — the native rectangle grown by [`WindowPadding`] on every edge.
//!   This is the space [`WindowApi`](super::WindowApi) speaks: `frame()` answers
//!   in it and the `set_*` methods take their arguments in it, so layout never
//!   has to know the OS frame.
//!
//! Expressing the difference once, here, is the point. While the arithmetic
//! lived inline on both sides, an odd-sized window lost a point on every read
//! and then moved one point per geometry commit — a floating window crept
//! downwards on every sideways nudge, and the mock modelled the same wrong
//! contract so no test could see it.

use bevy::math::IRect;

use super::{Origin, Size};

/// The distance between the two geometry spaces, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowPadding {
    pub horizontal: i32,
    pub vertical: i32,
}

impl WindowPadding {
    /// No padding: the two spaces coincide.
    pub const NONE: Self = Self {
        horizontal: 0,
        vertical: 0,
    };

    pub const fn new(horizontal: i32, vertical: i32) -> Self {
        Self {
            horizontal,
            vertical,
        }
    }
}

/// Grows a native rectangle into the padded space the window API speaks.
pub fn padded_frame(native: IRect, padding: WindowPadding) -> IRect {
    IRect::new(
        native.min.x - padding.horizontal,
        native.min.y - padding.vertical,
        native.max.x + padding.horizontal,
        native.max.y + padding.vertical,
    )
}

/// The native rectangle a padded frame stands for: the exact inverse of
/// [`padded_frame`], for every size, odd or even.
pub fn native_frame(padded: IRect, padding: WindowPadding) -> IRect {
    IRect::new(
        padded.min.x + padding.horizontal,
        padded.min.y + padding.vertical,
        padded.max.x - padding.horizontal,
        padded.max.y - padding.vertical,
    )
}

/// The origin of [`native_frame`], for position writes that keep the size.
pub fn native_origin(padded: Origin, padding: WindowPadding) -> Origin {
    Origin::new(padded.x + padding.horizontal, padded.y + padding.vertical)
}

/// The size of [`native_frame`], for size writes that keep the origin.
pub fn native_size(padded: Size, padding: WindowPadding) -> Size {
    Size::new(
        padded.x - 2 * padding.horizontal,
        padded.y - 2 * padding.vertical,
    )
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};

    use super::*;
    use crate::manager::irect_from;

    #[test]
    fn a_padded_frame_round_trip_does_not_drift_on_an_odd_size() {
        // The observed native frame is what the next commit writes back, so a
        // point lost on the way in is a point the window moves by: a floating
        // window whose height is odd crept one point downwards on every
        // horizontal nudge. Only the odd axis drifts, which is why moving east
        // moved the window down rather than sideways.
        let padding = WindowPadding::new(4, 4);
        let (width, height) = (500.0, 723.0);
        let native_y = |y: i32| {
            let native = CGRect::new(
                CGPoint::new(485.0, f64::from(y)),
                CGSize::new(width, height),
            );
            let padded = padded_frame(irect_from(native), padding);
            native_origin(padded.min, padding).y
        };

        let mut y = 133;
        for step in 1..=5 {
            y = native_y(y);
            assert_eq!(y, 133, "commit {step} moved the window to y={y}");
        }

        // An even height never drifted, and must not start to.
        let even = CGRect::new(CGPoint::new(485.0, 133.0), CGSize::new(500.0, 722.0));
        let padded = padded_frame(irect_from(even), padding);
        assert_eq!(native_origin(padded.min, padding).y, 133);
        assert_eq!(irect_from(even), IRect::new(485, 133, 985, 855));
        // The two spaces are exact inverses in both directions.
        assert_eq!(native_frame(padded, padding), irect_from(even));
    }
}
