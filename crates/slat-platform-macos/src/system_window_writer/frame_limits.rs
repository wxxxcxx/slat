//! The size limits one clamped frame write applies to the size axis.

use slat_platform_api::legacy::{Rect, WindowLimits};

pub(crate) fn clamp_frame(frame: Rect, limits: WindowLimits) -> Rect {
    Rect::new(
        frame.origin.x,
        frame.origin.y,
        clamp_axis(frame.size.width, limits.min_width, limits.max_width),
        clamp_axis(frame.size.height, limits.min_height, limits.max_height),
    )
}

fn clamp_axis(value: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let mut value = value;
    if let Some(minimum) = minimum.filter(|minimum| *minimum > 0.0) {
        value = value.max(minimum);
    }
    if let Some(maximum) = maximum.filter(|maximum| *maximum > 0.0 && *maximum < 50_000.0) {
        value = value.min(maximum);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::clamp_frame;
    use slat_platform_api::legacy::{Rect, WindowLimits};

    /// A clamped frame keeps the target origin and clamps only the size.
    #[test]
    fn clamping_keeps_the_origin_and_clamps_the_size() {
        let limits = WindowLimits {
            min_width: Some(200.0),
            min_height: Some(150.0),
            max_width: Some(400.0),
            max_height: Some(300.0),
            min_width_known: true,
            min_height_known: true,
            max_width_known: true,
            max_height_known: true,
        };
        let clamped = clamp_frame(Rect::new(10.0, 20.0, 50.0, 900.0), limits);
        assert_eq!(clamped, Rect::new(10.0, 20.0, 200.0, 300.0));
    }
}
