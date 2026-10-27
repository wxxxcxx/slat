//! Column Tabs floating-bar configuration.
//!
//! The Column Tabs bar is Spool-owned chrome outside the column content. Its
//! geometry is deliberately absent from column layout: thickness, length,
//! alignment, and offset affect only the overlay. See [ADR
//! 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md).

use serde::Deserialize;

/// Default bar thickness in points, perpendicular to the column edge.
pub const DEFAULT_BAR_THICKNESS: f64 = 28.0;
/// Smallest accepted bar thickness in points.
pub const MIN_BAR_THICKNESS: f64 = 16.0;
/// Largest accepted bar thickness in points.
pub const MAX_BAR_THICKNESS: f64 = 72.0;
/// Default fraction of the column edge covered by the bar.
pub const DEFAULT_BAR_LENGTH_RATIO: f64 = 1.0;
/// Smallest accepted bar length ratio.
pub const MIN_BAR_LENGTH_RATIO: f64 = 0.1;
/// Largest accepted bar length ratio.
pub const MAX_BAR_LENGTH_RATIO: f64 = 1.0;
/// Default icon size in points.
pub const DEFAULT_ICON_SIZE: f64 = 16.0;
/// Smallest accepted icon size in points.
pub const MIN_ICON_SIZE: f64 = 6.0;
/// Largest accepted icon size in points.
pub const MAX_ICON_SIZE: f64 = 48.0;
/// Default spacing between icon cells in points.
pub const DEFAULT_ICON_SPACING: f64 = 0.0;
/// Default visual corner radius in points.
pub const DEFAULT_CORNER_RADIUS: f64 = 6.0;
/// Room, in points, kept on each side of an icon across the bar thickness.
pub const MIN_BAR_INSET: f64 = 2.0;

/// Where the floating Column Tabs bar sits relative to column content.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabsBarPosition {
    /// Outside the content's left edge.
    #[default]
    Left,
    /// Outside the content's right edge.
    Right,
    /// Outside the content's top edge.
    Top,
    /// Outside the content's bottom edge.
    Bottom,
}

impl TabsBarPosition {
    /// The configured spelling, used by diagnostics and inspection output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }

    /// Whether icons flow vertically over the bar's length.
    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Where the bar sits along the column edge it follows.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabsBarAlignment {
    /// Align the bar's start with the column's start edge.
    Start,
    /// Center the bar on the column edge.
    #[default]
    Center,
    /// Align the bar's end with the column's end edge.
    End,
}

impl TabsBarAlignment {
    /// The configured spelling, used by diagnostics and inspection output.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Center => "center",
            Self::End => "end",
        }
    }
}

/// The strict `column_tabs` configuration table.
///
/// ```lua
/// spool.setup {
///   column_tabs = {
///     bar_position = "left",
///     bar_thickness = 28,
///     bar_length_ratio = 1.0,
///     bar_alignment = "center",
///     bar_offset = 0,
///     icon_size = 16,
///     icon_spacing = 0,
///     corner_radius = 6,
///   },
/// }
/// ```
///
/// The removed `bar_width` and `bar_height` keys are rejected rather than
/// silently ignored.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ColumnTabsPreferences {
    /// Side of the column content the floating bar sits on. Default: `left`.
    pub bar_position: TabsBarPosition,
    /// Perpendicular bar thickness in points. Default: 28, range 16-72.
    pub bar_thickness: f64,
    /// Fraction of the column edge used as the bar length. Default: 1.0,
    /// range 0.1-1.0.
    pub bar_length_ratio: f64,
    /// Placement along the selected column edge. Default: `center`.
    pub bar_alignment: TabsBarAlignment,
    /// Outward offset in points. Positive moves away from content; negative
    /// overlaps it. Default: 0.
    pub bar_offset: f64,
    /// One icon's edge length in points. Default: 16, range 6-48.
    pub icon_size: f64,
    /// Gap between icon cells in points. Default: 0.
    pub icon_spacing: f64,
    /// Visual corner radius in points. Default: 6.
    pub corner_radius: f64,
}

impl Default for ColumnTabsPreferences {
    fn default() -> Self {
        Self {
            bar_position: TabsBarPosition::Left,
            bar_thickness: DEFAULT_BAR_THICKNESS,
            bar_length_ratio: DEFAULT_BAR_LENGTH_RATIO,
            bar_alignment: TabsBarAlignment::Center,
            bar_offset: 0.0,
            icon_size: DEFAULT_ICON_SIZE,
            icon_spacing: DEFAULT_ICON_SPACING,
            corner_radius: DEFAULT_CORNER_RADIUS,
        }
    }
}

impl ColumnTabsPreferences {
    /// Rejects values outside the accepted ranges or an icon that cannot fit
    /// inside the perpendicular bar thickness. A rejected reload keeps the
    /// previous configuration live.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("bar_thickness", self.bar_thickness),
            ("bar_length_ratio", self.bar_length_ratio),
            ("bar_offset", self.bar_offset),
            ("icon_size", self.icon_size),
            ("icon_spacing", self.icon_spacing),
            ("corner_radius", self.corner_radius),
        ] {
            if !value.is_finite() {
                return Err(format!("spool.setup: column_tabs.{name} must be finite"));
            }
        }
        if !(MIN_BAR_THICKNESS..=MAX_BAR_THICKNESS).contains(&self.bar_thickness) {
            return Err(format!(
                "spool.setup: column_tabs.bar_thickness must be between {MIN_BAR_THICKNESS} and {MAX_BAR_THICKNESS}"
            ));
        }
        if !(MIN_BAR_LENGTH_RATIO..=MAX_BAR_LENGTH_RATIO).contains(&self.bar_length_ratio) {
            return Err(format!(
                "spool.setup: column_tabs.bar_length_ratio must be between {MIN_BAR_LENGTH_RATIO} and {MAX_BAR_LENGTH_RATIO}"
            ));
        }
        if !(MIN_ICON_SIZE..=MAX_ICON_SIZE).contains(&self.icon_size) {
            return Err(format!(
                "spool.setup: column_tabs.icon_size must be between {MIN_ICON_SIZE} and {MAX_ICON_SIZE}"
            ));
        }
        if self.icon_spacing < 0.0 {
            return Err("spool.setup: column_tabs.icon_spacing must be non-negative".into());
        }
        if self.corner_radius < 0.0 {
            return Err("spool.setup: column_tabs.corner_radius must be non-negative".into());
        }
        if self.icon_size + 2.0 * MIN_BAR_INSET > self.bar_thickness {
            return Err(format!(
                "spool.setup: column_tabs.icon_size {} does not fit in column_tabs.bar_thickness {} (needs {MIN_BAR_INSET}pt on each side)",
                self.icon_size, self.bar_thickness
            ));
        }
        Ok(())
    }

    /// Bar thickness in slot points.
    #[must_use]
    pub fn bar_thickness_points(self) -> i32 {
        round_points(self.bar_thickness)
    }

    /// Outward bar offset in slot points.
    #[must_use]
    pub fn bar_offset_points(self) -> i32 {
        round_points(self.bar_offset)
    }

    /// Icon edge length in slot points.
    #[must_use]
    pub fn icon_size_points(self) -> i32 {
        round_points(self.icon_size)
    }

    /// Gap between icon cells in slot points.
    #[must_use]
    pub fn icon_spacing_points(self) -> i32 {
        round_points(self.icon_spacing)
    }
}

fn round_points(value: f64) -> i32 {
    let rounded = value.round();
    if rounded >= f64::from(i32::MAX) {
        i32::MAX
    } else if rounded <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the finite value was clamped to the i32 range first"
        )]
        let points = rounded as i32;
        points
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_floating_bar_contract() {
        let preferences = ColumnTabsPreferences::default();
        assert_eq!(preferences.bar_position, TabsBarPosition::Left);
        assert!((preferences.bar_thickness - 28.0).abs() < f64::EPSILON);
        assert!((preferences.bar_length_ratio - 1.0).abs() < f64::EPSILON);
        assert_eq!(preferences.bar_alignment, TabsBarAlignment::Center);
        assert!((preferences.bar_offset - 0.0).abs() < f64::EPSILON);
        assert!((preferences.icon_size - 16.0).abs() < f64::EPSILON);
        assert!((preferences.icon_spacing - 0.0).abs() < f64::EPSILON);
        assert!((preferences.corner_radius - 6.0).abs() < f64::EPSILON);
        assert_eq!(preferences.bar_thickness_points(), 28);
        assert_eq!(preferences.bar_offset_points(), 0);
        assert_eq!(preferences.icon_size_points(), 16);
        assert_eq!(preferences.icon_spacing_points(), 0);
    }

    #[test]
    fn all_four_positions_and_alignments_round_trip_through_deserialization() {
        for (position, vertical) in [
            ("left", true),
            ("right", true),
            ("top", false),
            ("bottom", false),
        ] {
            let value: TabsBarPosition =
                serde_json::from_str(&format!("\"{position}\"")).expect("valid position");
            assert_eq!(value.as_str(), position);
            assert_eq!(value.is_vertical(), vertical);
        }
        for alignment in ["start", "center", "end"] {
            let value: TabsBarAlignment =
                serde_json::from_str(&format!("\"{alignment}\"")).expect("valid alignment");
            assert_eq!(value.as_str(), alignment);
        }
    }

    #[test]
    fn bar_and_icon_ranges_are_enforced() {
        for thickness in [MIN_BAR_THICKNESS, MAX_BAR_THICKNESS] {
            assert!(
                ColumnTabsPreferences {
                    bar_thickness: thickness,
                    icon_size: MIN_ICON_SIZE,
                    ..Default::default()
                }
                .validate()
                .is_ok()
            );
        }
        for ratio in [MIN_BAR_LENGTH_RATIO, MAX_BAR_LENGTH_RATIO] {
            assert!(
                ColumnTabsPreferences {
                    bar_length_ratio: ratio,
                    ..Default::default()
                }
                .validate()
                .is_ok()
            );
        }
        for icon_size in [MIN_ICON_SIZE, MAX_ICON_SIZE] {
            assert!(
                ColumnTabsPreferences {
                    bar_thickness: MAX_BAR_THICKNESS,
                    icon_size,
                    ..Default::default()
                }
                .validate()
                .is_ok()
            );
        }
        for invalid in [
            ColumnTabsPreferences {
                bar_thickness: MIN_BAR_THICKNESS - 1.0,
                ..Default::default()
            },
            ColumnTabsPreferences {
                bar_thickness: MAX_BAR_THICKNESS + 1.0,
                ..Default::default()
            },
            ColumnTabsPreferences {
                bar_length_ratio: MIN_BAR_LENGTH_RATIO - 0.1,
                ..Default::default()
            },
            ColumnTabsPreferences {
                bar_length_ratio: MAX_BAR_LENGTH_RATIO + 0.1,
                ..Default::default()
            },
            ColumnTabsPreferences {
                icon_size: MIN_ICON_SIZE - 1.0,
                ..Default::default()
            },
            ColumnTabsPreferences {
                icon_size: MAX_ICON_SIZE + 1.0,
                bar_thickness: MAX_BAR_THICKNESS,
                ..Default::default()
            },
            ColumnTabsPreferences {
                bar_thickness: 16.0,
                icon_size: 16.0,
                ..Default::default()
            },
            ColumnTabsPreferences {
                icon_spacing: -1.0,
                ..Default::default()
            },
            ColumnTabsPreferences {
                corner_radius: -1.0,
                ..Default::default()
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?} must be rejected");
        }
    }
}
