//! Column Tabs configuration: which side the bar sits on, how wide it is, and
//! how big its icons are.
//!
//! A Column Tabs column shows one stack item filling the column's window
//! viewport at a time, with a clickable vertical bar of application icons beside
//! that viewport. The bar is Spool-owned chrome and it is **additive**: the
//! column's window content keeps its full width, and the column reserves the bar
//! width next to it ([ADR
//! 0045](../../docs/adr/0045-column-tabs-bar-is-additive-side-chrome.md)). No
//! window is ever drawn under the bar, and the bar never narrows a window.

use serde::Deserialize;

/// Default bar width in points.
pub const DEFAULT_BAR_WIDTH: f64 = 28.0;
/// Smallest accepted bar width in points.
pub const MIN_BAR_WIDTH: f64 = 16.0;
/// Largest accepted bar width in points.
pub const MAX_BAR_WIDTH: f64 = 72.0;
/// Default icon size in points.
pub const DEFAULT_ICON_SIZE: f64 = 16.0;
/// Smallest accepted icon size in points.
pub const MIN_ICON_SIZE: f64 = 6.0;
/// Largest accepted icon size in points.
pub const MAX_ICON_SIZE: f64 = 48.0;
/// Room, in points, kept on each side of an icon inside its bar slot.
/// An icon plus this inset twice must fit the bar width, and it is also the
/// margin the vertical icon stack leaves before the bar's own top and bottom.
pub const MIN_BAR_INSET: f64 = 2.0;

/// Where the Column Tabs bar sits relative to the column's window content.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabsBarPosition {
    /// The bar is the column's leftmost band; window content starts after it.
    Left,
    /// The bar is the column's rightmost band; window content ends before it.
    #[default]
    Right,
}

impl TabsBarPosition {
    /// The configured spelling, used by diagnostics and inspection output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// The `column_tabs` configuration table.
///
/// ```lua
/// spool.setup {
///   column_tabs = {
///     bar_position = "right", -- or "left"
///     bar_width = 28,
///     icon_size = 16,
///   },
/// }
/// ```
///
/// The table is strict: an unknown key is an error, so the removed
/// `bar_height`/`"top"`/`"bottom"` spellings are rejected instead of being
/// silently ignored.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ColumnTabsPreferences {
    /// Which side of the column's content the bar occupies. Default: `right`.
    pub bar_position: TabsBarPosition,
    /// Bar width in points. Default: 28, accepted range 16–72.
    pub bar_width: f64,
    /// One icon's edge length in points. Default: 16, accepted range 6–48, and
    /// it must fit inside the bar with [`MIN_BAR_INSET`] on both sides.
    pub icon_size: f64,
}

impl Default for ColumnTabsPreferences {
    fn default() -> Self {
        Self {
            bar_position: TabsBarPosition::Right,
            bar_width: DEFAULT_BAR_WIDTH,
            icon_size: DEFAULT_ICON_SIZE,
        }
    }
}

impl ColumnTabsPreferences {
    /// Rejects a bar that cannot hold its icons, or values outside the accepted
    /// ranges. A rejected reload keeps the previous configuration live.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [("bar_width", self.bar_width), ("icon_size", self.icon_size)] {
            if !value.is_finite() {
                return Err(format!("spool.setup: column_tabs.{name} must be finite"));
            }
        }
        if !(MIN_BAR_WIDTH..=MAX_BAR_WIDTH).contains(&self.bar_width) {
            return Err(format!(
                "spool.setup: column_tabs.bar_width must be between {MIN_BAR_WIDTH} and {MAX_BAR_WIDTH}"
            ));
        }
        if !(MIN_ICON_SIZE..=MAX_ICON_SIZE).contains(&self.icon_size) {
            return Err(format!(
                "spool.setup: column_tabs.icon_size must be between {MIN_ICON_SIZE} and {MAX_ICON_SIZE}"
            ));
        }
        if self.icon_size + 2.0 * MIN_BAR_INSET > self.bar_width {
            return Err(format!(
                "spool.setup: column_tabs.icon_size {} does not fit in column_tabs.bar_width {} (needs {MIN_BAR_INSET}pt on each side)",
                self.icon_size, self.bar_width
            ));
        }
        Ok(())
    }

    /// Bar width in slot points, as the geometry stage consumes it.
    #[must_use]
    pub fn bar_width_points(self) -> i32 {
        round_points(self.bar_width)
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
    fn defaults_are_a_right_side_bar_28_wide_with_16_point_icons() {
        let preferences = ColumnTabsPreferences::default();
        assert_eq!(preferences.bar_position, TabsBarPosition::Right);
        assert!((preferences.bar_width - 28.0).abs() < f64::EPSILON);
        assert!((preferences.icon_size - 16.0).abs() < f64::EPSILON);
        assert!(preferences.validate().is_ok());
        assert_eq!(preferences.bar_width_points(), 28);
        assert_eq!(preferences.icon_size_points(), 16);
    }

    #[test]
    fn the_two_sides_round_trip_through_their_wire_spellings() {
        assert_eq!(TabsBarPosition::Left.as_str(), "left");
        assert_eq!(TabsBarPosition::Right.as_str(), "right");
        for (spelling, expected) in [
            ("left", TabsBarPosition::Left),
            ("right", TabsBarPosition::Right),
        ] {
            let parsed = TabsBarPosition::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(spelling))
            .expect("bar side spelling");
            assert_eq!(parsed, expected);
        }
    }

    #[test]
    fn the_removed_vertical_spellings_are_rejected() {
        for spelling in ["top", "bottom"] {
            let parsed = TabsBarPosition::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(spelling));
            assert!(
                parsed.is_err(),
                "the removed bar position {spelling:?} must not deserialize"
            );
        }
    }

    #[test]
    fn bar_width_outside_the_range_is_rejected() {
        for width in [0.0, 15.0, 73.0, f64::INFINITY, f64::NAN] {
            let preferences = ColumnTabsPreferences {
                bar_width: width,
                ..ColumnTabsPreferences::default()
            };
            assert!(
                preferences.validate().is_err(),
                "bar_width {width} must be rejected"
            );
        }
    }

    #[test]
    fn icon_size_outside_the_range_is_rejected() {
        for icon in [0.0, 5.0, 49.0, f64::NAN] {
            let preferences = ColumnTabsPreferences {
                icon_size: icon,
                bar_width: MAX_BAR_WIDTH,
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
            bar_width: 16.0,
            icon_size: 16.0,
            ..ColumnTabsPreferences::default()
        };
        assert!(
            preferences.validate().is_err(),
            "an icon filling the whole bar leaves no inset"
        );
        let fitting = ColumnTabsPreferences {
            bar_width: 16.0,
            icon_size: 12.0,
            ..ColumnTabsPreferences::default()
        };
        assert!(fitting.validate().is_ok());
    }
}
