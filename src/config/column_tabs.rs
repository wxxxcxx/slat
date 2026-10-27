//! Column Tabs floating-bar configuration.
//!
//! The Column Tabs bar is Spool-owned chrome outside the column content. Its
//! geometry is deliberately absent from column layout: thickness, length,
//! alignment, offset, colors, icon padding, and the tooltip switch affect only
//! the overlay. See [ADR
//! 0049](../../docs/adr/0049-column-tabs-bar-floats-outside-column-layout.md)
//! and [ADR
//! 0050](../../docs/adr/0050-column-tabs-bar-appearance-and-interaction.md).

use serde::Deserialize;

use crate::util::Color;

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
/// Default room, in points, kept on each side of an icon across the bar's
/// thickness.
pub const DEFAULT_ICON_PADDING: f64 = 2.0;
/// Default spacing between icon cells in points.
pub const DEFAULT_ICON_SPACING: f64 = 0.0;
/// Default visual corner radius in points.
pub const DEFAULT_CORNER_RADIUS: f64 = 6.0;
/// Default plate color: a dark, mostly opaque chrome surface.
pub const DEFAULT_BACKGROUND_COLOR: &str = "#0F0F0F8C";
/// Default fill behind the column's active item.
pub const DEFAULT_ACTIVE_COLOR: &str = "#FFFFFF38";
/// Default fill behind the icon under the pointer.
pub const DEFAULT_HOVER_COLOR: &str = "#FFFFFF24";
/// Default fill behind the icon the pointer is pressing.
pub const DEFAULT_PRESSED_COLOR: &str = "#FFFFFF40";

/// A default color spelled the way configuration spells it.
fn default_color(spelling: &str) -> Color {
    Color::parse_hex(spelling).unwrap_or(Color::TRANSPARENT)
}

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
///     icon_padding = 2,
///     icon_spacing = 0,
///     corner_radius = 6,
///     background_color = "#0F0F0F8C",
///     active_color = "#FFFFFF38",
///     hover_color = "#FFFFFF24",
///     pressed_color = "#FFFFFF40",
///     tooltip = true,
///   },
/// }
/// ```
///
/// The removed `bar_width` and `bar_height` keys are rejected rather than
/// silently ignored. Every color is parsed once by serde, so a malformed color
/// rejects the whole table and the previous configuration stays live.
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
    /// Room kept on each side of an icon across the bar thickness. Default: 2.
    /// Must be finite and non-negative, and `icon_size + 2 * icon_padding` must
    /// fit inside `bar_thickness`.
    pub icon_padding: f64,
    /// Gap between icon cells in points. Default: 0.
    pub icon_spacing: f64,
    /// Visual corner radius in points. Default: 6.
    pub corner_radius: f64,
    /// The bar plate's fill. Default: `#0F0F0F8C`.
    pub background_color: Color,
    /// The fill behind the active item's icon. Default: `#FFFFFF38`.
    pub active_color: Color,
    /// The fill behind the icon under the pointer. Default: `#FFFFFF24`.
    pub hover_color: Color,
    /// The fill behind the icon the pointer is pressing. Default: `#FFFFFF40`.
    pub pressed_color: Color,
    /// Whether hovering an icon may show its window title as a tooltip.
    /// Default: `true`.
    pub tooltip: bool,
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
            icon_padding: DEFAULT_ICON_PADDING,
            icon_spacing: DEFAULT_ICON_SPACING,
            corner_radius: DEFAULT_CORNER_RADIUS,
            background_color: default_color(DEFAULT_BACKGROUND_COLOR),
            active_color: default_color(DEFAULT_ACTIVE_COLOR),
            hover_color: default_color(DEFAULT_HOVER_COLOR),
            pressed_color: default_color(DEFAULT_PRESSED_COLOR),
            tooltip: true,
        }
    }
}

impl ColumnTabsPreferences {
    /// Rejects values outside the accepted ranges, a negative icon padding, or
    /// an icon that cannot fit inside the perpendicular bar thickness. A
    /// rejected reload keeps the previous configuration live.
    ///
    /// Colors are already typed [`Color`] values: a malformed color is refused
    /// while the table is deserialized, so it can never reach this check.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("bar_thickness", self.bar_thickness),
            ("bar_length_ratio", self.bar_length_ratio),
            ("bar_offset", self.bar_offset),
            ("icon_size", self.icon_size),
            ("icon_padding", self.icon_padding),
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
        if self.icon_padding < 0.0 {
            return Err("spool.setup: column_tabs.icon_padding must be non-negative".into());
        }
        if self.icon_spacing < 0.0 {
            return Err("spool.setup: column_tabs.icon_spacing must be non-negative".into());
        }
        if self.corner_radius < 0.0 {
            return Err("spool.setup: column_tabs.corner_radius must be non-negative".into());
        }
        if self.icon_size + 2.0 * self.icon_padding > self.bar_thickness {
            return Err(format!(
                "spool.setup: column_tabs.icon_size {} does not fit in column_tabs.bar_thickness {} with column_tabs.icon_padding {}pt on each side",
                self.icon_size, self.bar_thickness, self.icon_padding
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

    /// Room on each side of an icon in slot points.
    #[must_use]
    pub fn icon_padding_points(self) -> i32 {
        round_points(self.icon_padding)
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
        assert!((preferences.icon_padding - 2.0).abs() < f64::EPSILON);
        assert!((preferences.icon_spacing - 0.0).abs() < f64::EPSILON);
        assert!((preferences.corner_radius - 6.0).abs() < f64::EPSILON);
        assert_eq!(
            preferences.background_color,
            Color::from_u8(0x0F, 0x0F, 0x0F, 0x8C)
        );
        assert_eq!(
            preferences.active_color,
            Color::from_u8(0xFF, 0xFF, 0xFF, 0x38)
        );
        assert_eq!(
            preferences.hover_color,
            Color::from_u8(0xFF, 0xFF, 0xFF, 0x24)
        );
        assert_eq!(
            preferences.pressed_color,
            Color::from_u8(0xFF, 0xFF, 0xFF, 0x40)
        );
        assert!(preferences.tooltip, "the title tooltip is on by default");
        assert_eq!(preferences.bar_thickness_points(), 28);
        assert_eq!(preferences.bar_offset_points(), 0);
        assert_eq!(preferences.icon_size_points(), 16);
        assert_eq!(preferences.icon_padding_points(), 2);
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
    fn colors_accept_rgb_and_rgba_and_reject_every_other_spelling() {
        let preferences: ColumnTabsPreferences = serde_json::from_str(
            r##"{
                "background_color": "#102030",
                "active_color": "#40506080",
                "hover_color": "A0B0C0",
                "pressed_color": "#FF800080"
            }"##,
        )
        .expect("valid colors");
        assert_eq!(
            preferences.background_color,
            Color::from_u8(0x10, 0x20, 0x30, 0xFF)
        );
        assert_eq!(
            preferences.active_color,
            Color::from_u8(0x40, 0x50, 0x60, 0x80)
        );
        assert_eq!(
            preferences.hover_color,
            Color::from_u8(0xA0, 0xB0, 0xC0, 0xFF)
        );
        assert_eq!(
            preferences.pressed_color,
            Color::from_u8(0xFF, 0x80, 0x00, 0x80)
        );
        for color in ["\"broken\"", "\"#FFF\"", "\"#FFFFFFFF00\"", "12", "null"] {
            let source = format!(r#"{{"background_color": {color}}}"#);
            let error = serde_json::from_str::<ColumnTabsPreferences>(&source)
                .expect_err("an invalid color must be rejected");
            let message = error.to_string();
            assert!(
                message.contains("#RRGGBB") || message.contains("expected a string"),
                "the error must reject the value as a color: {message}"
            );
        }
    }

    #[test]
    fn the_tooltip_switch_defaults_on_and_reads_a_boolean() {
        assert!(ColumnTabsPreferences::default().tooltip);
        let off: ColumnTabsPreferences =
            serde_json::from_str(r#"{"tooltip": false}"#).expect("valid table");
        assert!(!off.tooltip);
        assert!(
            serde_json::from_str::<ColumnTabsPreferences>(r#"{"tooltip": "yes"}"#).is_err(),
            "tooltip is a boolean, not a truthy string"
        );
    }

    #[test]
    fn unknown_fields_stay_strict() {
        for key in ["bar_width", "bar_height", "unknown_key"] {
            let source = format!("{{\"{key}\": 28}}");
            let error = serde_json::from_str::<ColumnTabsPreferences>(&source)
                .expect_err("an unknown field rejects the whole table");
            assert!(
                error.to_string().contains("unknown field"),
                "the error must name the rejected field: {error}"
            );
        }
    }

    #[test]
    fn icon_padding_is_finite_non_negative_and_must_fit_inside_the_thickness() {
        for padding in [0.0, 2.0, 4.0] {
            assert!(
                ColumnTabsPreferences {
                    bar_thickness: 24.0,
                    icon_size: 16.0,
                    icon_padding: padding,
                    ..Default::default()
                }
                .validate()
                .is_ok(),
                "{padding}pt of padding fits 16pt of icon in a 24pt bar"
            );
        }
        for padding in [-1.0, -0.5] {
            let error = ColumnTabsPreferences {
                icon_padding: padding,
                ..Default::default()
            }
            .validate()
            .expect_err("negative padding is rejected");
            assert!(error.contains("icon_padding"), "{error}");
        }
        let error = ColumnTabsPreferences {
            icon_padding: f64::NAN,
            ..Default::default()
        }
        .validate()
        .expect_err("non-finite padding is rejected");
        assert!(error.contains("icon_padding"), "{error}");
        let error = ColumnTabsPreferences {
            bar_thickness: 20.0,
            icon_size: 16.0,
            icon_padding: 3.0,
            ..Default::default()
        }
        .validate()
        .expect_err("16pt of icon and 3pt of padding each side needs 22pt");
        assert!(error.contains("icon_padding"), "{error}");
        // Exactly filling the thickness is legal: no room is left over.
        assert!(
            ColumnTabsPreferences {
                bar_thickness: 20.0,
                icon_size: 16.0,
                icon_padding: 2.0,
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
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
