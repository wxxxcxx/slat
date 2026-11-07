//! Column Tabs floating-bar configuration.
//!
//! The Column Tabs bar is Spool-owned chrome inside the column content. Its
//! geometry is deliberately absent from column layout: the derived plate size,
//! placement, colors, icon padding, and tooltip switch affect only the overlay.
//! See [ADR
//! 0053](../../docs/adr/0053-column-tabs-bar-is-content-sized-inside-column.md).

use serde::Deserialize;

use crate::util::Color;

/// Default icon-content inset inside its clickable cell.
pub const DEFAULT_ICON_PADDING: f64 = 4.0;
/// Default padding between the icon band and the bar plate.
pub const DEFAULT_BAR_PADDING: f64 = 3.0;
/// Default icon size in points.
pub const DEFAULT_ICON_SIZE: f64 = 16.0;
/// Smallest accepted icon size in points.
pub const MIN_ICON_SIZE: f64 = 6.0;
/// Largest accepted icon size in points.
pub const MAX_ICON_SIZE: f64 = 48.0;
/// Default spacing between icon cells in points.
pub const DEFAULT_ICON_SPACING: f64 = 2.0;
/// Smallest accepted clickable cell edge in points.
pub const MIN_CELL_SIZE: f64 = 16.0;
/// Largest accepted derived bar thickness in points.
pub const MAX_BAR_THICKNESS: f64 = 72.0;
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

/// Where the floating Column Tabs bar sits inside column content.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabsBarPosition {
    /// Inside the content's left edge.
    Left,
    /// Inside the content's right edge.
    #[default]
    Right,
    /// Inside the content's top edge.
    Top,
    /// Inside the content's bottom edge.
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
///     bar_position = "right",
///     bar_alignment = "center",
///     bar_inset = 2,
///     icon_size = 16,
///     icon_padding = 4,
///     icon_spacing = 2,
///     bar_padding = 3,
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
/// Removed geometry keys are rejected rather than silently ignored. Every color
/// is parsed once by serde, so a malformed color rejects the whole table and
/// the previous configuration stays live.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ColumnTabsPreferences {
    /// Side of the column content the floating bar sits on. Default: `right`.
    pub bar_position: TabsBarPosition,
    /// Placement along the selected column edge. Default: `center`.
    pub bar_alignment: TabsBarAlignment,
    /// Distance inward from the selected content edge. Default: 0.
    pub bar_inset: f64,
    /// One icon's drawn edge length in points. Default: 16, range 6-48.
    pub icon_size: f64,
    /// Room on each side of the icon inside its clickable cell. Default: 4.
    pub icon_padding: f64,
    /// Gap between icon cells in points. Default: 2.
    pub icon_spacing: f64,
    /// Room between the icon band and the bar plate. Default: 3.
    pub bar_padding: f64,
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
            bar_position: TabsBarPosition::Right,
            bar_alignment: TabsBarAlignment::Center,
            bar_inset: 2.0,
            icon_size: DEFAULT_ICON_SIZE,
            icon_padding: DEFAULT_ICON_PADDING,
            icon_spacing: DEFAULT_ICON_SPACING,
            bar_padding: DEFAULT_BAR_PADDING,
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
    /// Rejects invalid geometry or non-finite values. A rejected reload keeps the
    /// previous configuration live.
    ///
    /// Colors are already typed [`Color`] values: a malformed color is refused
    /// while the table is deserialized, so it can never reach this check.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("bar_inset", self.bar_inset),
            ("icon_size", self.icon_size),
            ("icon_padding", self.icon_padding),
            ("icon_spacing", self.icon_spacing),
            ("bar_padding", self.bar_padding),
            ("corner_radius", self.corner_radius),
        ] {
            if !value.is_finite() {
                return Err(format!("spool.setup: column_tabs.{name} must be finite"));
            }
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
        if self.bar_padding < 0.0 {
            return Err("spool.setup: column_tabs.bar_padding must be non-negative".into());
        }
        if self.bar_inset < 0.0 {
            return Err("spool.setup: column_tabs.bar_inset must be non-negative".into());
        }
        if self.corner_radius < 0.0 {
            return Err("spool.setup: column_tabs.corner_radius must be non-negative".into());
        }
        let cell = self.icon_size + 2.0 * self.icon_padding;
        if cell < MIN_CELL_SIZE {
            return Err(format!(
                "spool.setup: column_tabs.icon_size plus twice icon_padding must be at least {MIN_CELL_SIZE}pt"
            ));
        }
        if self.bar_thickness() > MAX_BAR_THICKNESS {
            return Err(format!(
                "spool.setup: derived column_tabs bar thickness must be at most {MAX_BAR_THICKNESS}pt"
            ));
        }
        Ok(())
    }

    /// One icon's clickable cell edge in points.
    #[must_use]
    pub fn cell_size(self) -> f64 {
        self.icon_size + 2.0 * self.icon_padding
    }

    /// The bar's cross-axis edge in points.
    #[must_use]
    pub fn bar_thickness(self) -> f64 {
        self.cell_size() + 2.0 * self.bar_padding
    }

    /// Distance inward from the selected content edge in slot points.
    #[must_use]
    pub fn bar_inset_points(self) -> i32 {
        round_points(self.bar_inset)
    }

    /// One icon's clickable cell edge in slot points.
    #[must_use]
    pub fn cell_size_points(self) -> i32 {
        round_points(self.cell_size())
    }

    /// Derived bar thickness in slot points.
    #[must_use]
    pub fn bar_thickness_points(self) -> i32 {
        round_points(self.bar_thickness())
    }

    /// Icon edge length in slot points.
    #[must_use]
    pub fn icon_size_points(self) -> i32 {
        round_points(self.icon_size)
    }

    /// Cell inset around each icon in slot points.
    #[must_use]
    pub fn icon_padding_points(self) -> i32 {
        round_points(self.icon_padding)
    }

    /// Gap between icon cells in slot points.
    #[must_use]
    pub fn icon_spacing_points(self) -> i32 {
        round_points(self.icon_spacing)
    }

    /// Plate padding in slot points.
    #[must_use]
    pub fn bar_padding_points(self) -> i32 {
        round_points(self.bar_padding)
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
    fn defaults_measure_the_bar_from_its_icon_content() {
        let preferences = ColumnTabsPreferences::default();
        assert_eq!(preferences.bar_position, TabsBarPosition::Right);
        assert_eq!(preferences.bar_alignment, TabsBarAlignment::Center);
        assert!((preferences.bar_inset - 2.0).abs() < f64::EPSILON);
        assert!((preferences.icon_size - 16.0).abs() < f64::EPSILON);
        assert!((preferences.icon_padding - 4.0).abs() < f64::EPSILON);
        assert!((preferences.icon_spacing - 2.0).abs() < f64::EPSILON);
        assert!((preferences.bar_padding - 3.0).abs() < f64::EPSILON);
        assert!((preferences.cell_size() - 24.0).abs() < f64::EPSILON);
        assert!((preferences.bar_thickness() - 30.0).abs() < f64::EPSILON);
        assert_eq!(preferences.cell_size_points(), 24);
        assert_eq!(preferences.bar_thickness_points(), 30);
        assert_eq!(preferences.bar_inset_points(), 2);
        assert_eq!(preferences.icon_size_points(), 16);
        assert_eq!(preferences.icon_padding_points(), 4);
        assert_eq!(preferences.icon_spacing_points(), 2);
        assert_eq!(preferences.bar_padding_points(), 3);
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
    fn removed_geometry_and_unknown_fields_stay_strict() {
        for key in [
            "bar_location",
            "bar_thickness",
            "bar_length_ratio",
            "bar_offset",
            "bar_width",
            "bar_height",
            "unknown_key",
        ] {
            let source = format!("{{\"{key}\": 28}}");
            let error = serde_json::from_str::<ColumnTabsPreferences>(&source)
                .expect_err("a removed or unknown field rejects the whole table");
            assert!(
                error.to_string().contains("unknown field"),
                "the error must name the rejected field: {error}"
            );
        }
    }

    #[test]
    fn the_clickable_cell_and_plate_have_independent_geometry() {
        let preferences = ColumnTabsPreferences {
            icon_size: 16.0,
            icon_padding: 4.0,
            bar_padding: 3.0,
            ..Default::default()
        };
        assert!(preferences.validate().is_ok());
        assert!((preferences.cell_size() - 24.0).abs() < f64::EPSILON);
        assert!((preferences.bar_thickness() - 30.0).abs() < f64::EPSILON);
    }

    #[test]
    fn geometry_ranges_and_minimum_click_face_are_enforced() {
        for (icon_size, icon_padding, bar_padding) in [
            (MIN_ICON_SIZE, 5.0, 0.0),
            (16.0, 0.0, 0.0),
            (16.0, 4.0, 3.0),
            (MAX_ICON_SIZE, 0.0, 0.0),
        ] {
            let preferences = ColumnTabsPreferences {
                icon_size,
                icon_padding,
                bar_padding,
                ..Default::default()
            };
            assert!(preferences.validate().is_ok(), "{preferences:?}");
        }
        for (label, preferences) in [
            (
                "tiny cell",
                ColumnTabsPreferences {
                    icon_size: 6.0,
                    icon_padding: 0.0,
                    ..Default::default()
                },
            ),
            (
                "icon too small",
                ColumnTabsPreferences {
                    icon_size: MIN_ICON_SIZE - 1.0,
                    ..Default::default()
                },
            ),
            (
                "icon too large",
                ColumnTabsPreferences {
                    icon_size: MAX_ICON_SIZE + 1.0,
                    ..Default::default()
                },
            ),
            (
                "negative icon padding",
                ColumnTabsPreferences {
                    icon_padding: -1.0,
                    ..Default::default()
                },
            ),
            (
                "negative bar padding",
                ColumnTabsPreferences {
                    bar_padding: -1.0,
                    ..Default::default()
                },
            ),
            (
                "negative inset",
                ColumnTabsPreferences {
                    bar_inset: -1.0,
                    ..Default::default()
                },
            ),
            (
                "negative spacing",
                ColumnTabsPreferences {
                    icon_spacing: -1.0,
                    ..Default::default()
                },
            ),
            (
                "negative corner radius",
                ColumnTabsPreferences {
                    corner_radius: -1.0,
                    ..Default::default()
                },
            ),
            (
                "too thick",
                ColumnTabsPreferences {
                    icon_size: MAX_ICON_SIZE,
                    icon_padding: 12.0,
                    bar_padding: 1.0,
                    ..Default::default()
                },
            ),
            (
                "not finite",
                ColumnTabsPreferences {
                    icon_padding: f64::NAN,
                    ..Default::default()
                },
            ),
        ] {
            assert!(preferences.validate().is_err(), "{label} must be rejected");
        }
    }
}
