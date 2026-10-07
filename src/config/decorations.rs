use serde::{Deserialize, Deserializer, de};

#[derive(Deserialize, Clone, Debug, Default)]
pub struct DecorationsOptions {
    pub active: Option<GeneralDecorationsOptions>,
    pub inactive: Option<GeneralDecorationsOptions>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct GeneralDecorationsOptions {
    pub border: Option<GeneralBorderOptions>,
    pub dim: Option<GeneralDimOptions>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct GeneralBorderOptions {
    /// Is border enabled
    /// Default: false.
    pub enabled: Option<bool>,
    /// Hex color for the window border, e.g. "#FF0000".
    /// Default: "#FFFFFF" (white).
    pub color: Option<String>,
    /// Opacity of the window border (0.0–1.0).
    /// Default: 1.0.
    pub opacity: Option<f64>,

    /// Width of the window border in pixels.
    /// Default: 2.0.
    pub width: Option<f64>,
    /// Corner radius of the window border.
    /// Default: 10.0.
    #[serde(default, deserialize_with = "deserialize_border_radius_option")]
    pub radius: Option<BorderRadiusOption>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct GeneralDimOptions {
    /// Opacity of the dim overlay on inactive windows (0.0=off, 1.0=fully black).
    /// Default: 0.0 (disabled).
    pub opacity: Option<f32>,
    /// Opacity of the dim overlay on inactive windows when in Dark Mode.
    pub opacity_night: Option<f32>,
    /// Hex color for the dim overlay, e.g. "#000000".
    /// Default: "#000000" (black).
    pub color: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum BorderRadiusOption {
    Auto,
    Value(f64),
}

impl BorderRadiusOption {
    /// The radius `Auto` falls back to when no native corner radius can be
    /// detected. This is also the concrete value `Auto` resolves to on macOS
    /// versions without the native rounded-corner API, so the configuration
    /// path and the overlay path read one source for the fallback.
    pub const AUTO_FALLBACK_RADIUS: f64 = 10.0;

    /// Resolves this option to a concrete radius: `Auto` prefers the window's
    /// detected native radius and otherwise falls back to
    /// [`Self::AUTO_FALLBACK_RADIUS`], while explicit values are clamped at
    /// zero.
    #[must_use]
    pub fn resolved_radius(self, detected: Option<f64>) -> f64 {
        match self {
            Self::Auto => detected.unwrap_or(Self::AUTO_FALLBACK_RADIUS),
            Self::Value(value) => value.max(0.0),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BorderRadiusValue {
    Number(f64),
    Text(String),
}

pub fn deserialize_border_radius_option<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<BorderRadiusOption>, D::Error>
where
    D: Deserializer<'de>,
{
    let input = Option::<BorderRadiusValue>::deserialize(deserializer)?;
    input
        .map(|value| match value {
            BorderRadiusValue::Number(radius) => Ok(BorderRadiusOption::Value(radius)),
            BorderRadiusValue::Text(value) if value.eq_ignore_ascii_case("auto") => {
                Ok(BorderRadiusOption::Auto)
            }
            BorderRadiusValue::Text(value) => Err(de::Error::custom(format!(
                "invalid border_radius value: {value}. Expected a number or \"auto\"",
            ))),
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::BorderRadiusOption;

    #[test]
    #[allow(clippy::float_cmp)]
    fn auto_resolves_through_the_shared_fallback() {
        // The fallback is a single named constant shared by the configuration
        // and overlay paths.
        assert_eq!(BorderRadiusOption::AUTO_FALLBACK_RADIUS, 10.0);

        // `Auto` with no detected native radius uses the fallback...
        assert_eq!(
            BorderRadiusOption::Auto.resolved_radius(None),
            BorderRadiusOption::AUTO_FALLBACK_RADIUS
        );
        // ...and prefers the detected radius when one exists.
        assert_eq!(BorderRadiusOption::Auto.resolved_radius(Some(7.5)), 7.5);

        // Explicit values are clamped at zero and never touch the fallback.
        assert_eq!(BorderRadiusOption::Value(-3.0).resolved_radius(None), 0.0);
        assert_eq!(
            BorderRadiusOption::Value(4.0).resolved_radius(Some(9.0)),
            4.0
        );
    }
}
