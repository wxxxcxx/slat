//! Column Tabs configuration: where the bar sits and how tall it is.
//!
//! A Column Tabs column shows one stack item filling the column's window
//! viewport at a time, with a clickable bar of application icons above or below
//! that viewport. The bar is Spool-owned chrome, so its height is subtracted
//! from the window viewport rather than drawn over a window.

use serde::Deserialize;

/// Default bar height in points.
pub const DEFAULT_BAR_HEIGHT: f64 = 28.0;
/// Smallest accepted bar height in points.
pub const MIN_BAR_HEIGHT: f64 = 16.0;
/// Largest accepted bar height in points.
pub const MAX_BAR_HEIGHT: f64 = 72.0;
/// Default icon size in points.
pub const DEFAULT_ICON_SIZE: f64 = 16.0;
/// Smallest accepted icon size in points.
pub const MIN_ICON_SIZE: f64 = 6.0;
/// Largest accepted icon size in points.
pub const MAX_ICON_SIZE: f64 = 48.0;
/// Vertical room, in points, kept above and below an icon inside the bar.
/// An icon larger than the bar minus this margin does not fit.
pub const MIN_BAR_INSET: f64 = 2.0;

/// Where the Column Tabs bar sits relative to the column's window viewport.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabsBarPosition {
    /// The bar occupies the bottom of the column; windows use the area above it.
    #[default]
    Bottom,
    /// The bar occupies the top of the column; windows use the area below it.
    Top,
}

impl TabsBarPosition {
    /// The configured spelling, used by diagnostics and inspection output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
        }
    }
}

/// The `column_tabs` configuration table.
///
/// ```lua
/// spool.setup {
///   column_tabs = {
///     bar_position = "bottom", -- or "top"
///     bar_height = 28,
///     icon_size = 16,
///   },
/// }
/// ```
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct ColumnTabsPreferences {
    /// Which side of the column the bar occupies. Default: `bottom`.
    pub bar_position: TabsBarPosition,
    /// Bar height in points. Default: 28, accepted range 16–72.
    pub bar_height: f64,
    /// One icon's edge length in points. Default: 16, accepted range 6–48, and
    /// it must fit inside the bar with [`MIN_BAR_INSET`] on both sides.
    pub icon_size: f64,
}

impl Default for ColumnTabsPreferences {
    fn default() -> Self {
        Self {
            bar_position: TabsBarPosition::Bottom,
            bar_height: DEFAULT_BAR_HEIGHT,
            icon_size: DEFAULT_ICON_SIZE,
        }
    }
}

impl ColumnTabsPreferences {
    /// Rejects a bar that cannot hold its icons, or values outside the accepted
    /// ranges. A rejected reload keeps the previous configuration live.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("bar_height", self.bar_height),
            ("icon_size", self.icon_size),
        ] {
            if !value.is_finite() {
                return Err(format!("spool.setup: column_tabs.{name} must be finite"));
            }
        }
        if !(MIN_BAR_HEIGHT..=MAX_BAR_HEIGHT).contains(&self.bar_height) {
            return Err(format!(
                "spool.setup: column_tabs.bar_height must be between {MIN_BAR_HEIGHT} and {MAX_BAR_HEIGHT}"
            ));
        }
        if !(MIN_ICON_SIZE..=MAX_ICON_SIZE).contains(&self.icon_size) {
            return Err(format!(
                "spool.setup: column_tabs.icon_size must be between {MIN_ICON_SIZE} and {MAX_ICON_SIZE}"
            ));
        }
        if self.icon_size + 2.0 * MIN_BAR_INSET > self.bar_height {
            return Err(format!(
                "spool.setup: column_tabs.icon_size {} does not fit in column_tabs.bar_height {} (needs {MIN_BAR_INSET}pt on each side)",
                self.icon_size, self.bar_height
            ));
        }
        Ok(())
    }

    /// Bar height in slot points, as the geometry stage consumes it.
    #[must_use]
    pub fn bar_height_points(self) -> i32 {
        round_points(self.bar_height)
    }

    /// Icon edge length in slot points, as the overlay consumes it.
    #[must_use]
    pub fn icon_size_points(self) -> i32 {
        round_points(self.icon_size)
    }
}

fn round_points(value: f64) -> i32 {
    // Configuration is validated finite and within bounds before this runs; the
    // clamp keeps a hand-built preference from overflowing anyway.
    let rounded = value.round();
    if rounded <= 0.0 {
        return 0;
    }
    if rounded >= f64::from(i32::MAX) {
        return i32::MAX;
    }
    #[allow(clippy::cast_possible_truncation, reason = "range checked above")]
    {
        rounded as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_bottom_28_and_16() {
        let preferences = ColumnTabsPreferences::default();
        assert_eq!(preferences.bar_position, TabsBarPosition::Bottom);
        assert!((preferences.bar_height - 28.0).abs() < f64::EPSILON);
        assert!((preferences.icon_size - 16.0).abs() < f64::EPSILON);
        assert!(preferences.validate().is_ok());
        assert_eq!(preferences.bar_height_points(), 28);
        assert_eq!(preferences.icon_size_points(), 16);
    }

    #[test]
    fn top_position_round_trips_through_its_wire_spelling() {
        assert_eq!(TabsBarPosition::Top.as_str(), "top");
        assert_eq!(TabsBarPosition::Bottom.as_str(), "bottom");
        for (spelling, expected) in [
            ("top", TabsBarPosition::Top),
            ("bottom", TabsBarPosition::Bottom),
        ] {
            let parsed = TabsBarPosition::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(spelling))
            .expect("bar position spelling");
            assert_eq!(parsed, expected);
        }
    }

    #[test]
    fn bar_height_outside_the_range_is_rejected() {
        for height in [0.0, 15.0, 73.0, f64::INFINITY, f64::NAN] {
            let preferences = ColumnTabsPreferences {
                bar_height: height,
                ..ColumnTabsPreferences::default()
            };
            assert!(
                preferences.validate().is_err(),
                "bar_height {height} must be rejected"
            );
        }
    }

    #[test]
    fn icon_size_outside_the_range_is_rejected() {
        for icon in [0.0, 5.0, 49.0, f64::NAN] {
            let preferences = ColumnTabsPreferences {
                icon_size: icon,
                ..ColumnTabsPreferences::default()
            };
            assert!(
                preferences.validate().is_err(),
                "icon_size {icon} must be rejected"
            );
        }
    }

    #[test]
    fn an_icon_larger_than_its_bar_is_rejected() {
        let preferences = ColumnTabsPreferences {
            bar_height: 16.0,
            icon_size: 16.0,
            ..ColumnTabsPreferences::default()
        };
        assert!(
            preferences.validate().is_err(),
            "an icon filling the whole bar leaves no inset"
        );
        let fitting = ColumnTabsPreferences {
            bar_height: 16.0,
            icon_size: 12.0,
            ..ColumnTabsPreferences::default()
        };
        assert!(fitting.validate().is_ok());
    }
}
