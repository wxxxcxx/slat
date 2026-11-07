use serde::{Deserialize, Deserializer, de};

use super::layout::BarMetrics;
use crate::util::Color;

/// Default exposure step between the layers of a collapsed Space's deck, in
/// points. The deck's lane is `(layers - 1) * step + icon_size` wide, so the
/// default reproduces the shipped geometry: three visible steps of 5pt beside
/// a 20pt icon.
pub const DEFAULT_COLLAPSED_ICON_STEP: f64 = 5.0;
/// Smallest accepted collapsed deck exposure step in points.
pub const MIN_COLLAPSED_ICON_STEP: f64 = 1.0;
/// Largest accepted collapsed deck exposure step in points.
pub const MAX_COLLAPSED_ICON_STEP: f64 = 24.0;
/// Smallest point size the toolbar symbol is drawn at, whatever the scale says:
/// below this the SF Symbol reads as a smudge rather than a control.
pub const MIN_TOOLBAR_SYMBOL_POINT_SIZE: f64 = 11.0;
/// Default toolbar symbol size as a fraction of the button's own width.
pub const DEFAULT_TOOLBAR_ICON_SCALE: f64 = 0.62;
/// Smallest accepted toolbar icon scale.
pub const MIN_TOOLBAR_ICON_SCALE: f64 = 0.3;
/// Largest accepted toolbar icon scale.
pub const MAX_TOOLBAR_ICON_SCALE: f64 = 1.0;
/// Default wash drawn behind the icon under the pointer. The 8-bit spelling of
/// the 14% white the prototype settled on.
pub const DEFAULT_HOVER_COLOR: &str = "#FFFFFF24";
/// Default corner radius of that wash in points.
pub const DEFAULT_HOVER_CORNER_RADIUS: f64 = 6.0;
/// Largest accepted wash corner radius, in points.
pub const MAX_HOVER_CORNER_RADIUS: f64 = 20.0;
/// Default scale a held press shrinks the icon to around its centre.
pub const DEFAULT_PRESS_SCALE: f64 = 0.86;
/// Smallest accepted press scale.
pub const MIN_PRESS_SCALE: f64 = 0.5;
/// Largest accepted press scale.
pub const MAX_PRESS_SCALE: f64 = 1.0;
/// Default fraction of `selection_color`'s alpha used by the focus fill. The
/// outline and the indicator keep the full colour.
pub const DEFAULT_SELECTION_FILL_OPACITY: f64 = 0.35;
/// Default hover hold, in milliseconds, before the tooltip appears. Long enough
/// to pass over an icon silently, short enough to feel alive.
pub const DEFAULT_TOOLTIP_DELAY_MS: u64 = 300;
/// Largest accepted tooltip delay, in milliseconds.
pub const MAX_TOOLTIP_DELAY_MS: u64 = 5000;
/// Default tooltip panel fill.
pub const DEFAULT_TOOLTIP_BACKGROUND_COLOR: &str = "#000000C7";
/// Default tooltip text colour.
pub const DEFAULT_TOOLTIP_FOREGROUND_COLOR: &str = "#FFFFFF";
/// Default tooltip corner radius, in points.
pub const DEFAULT_TOOLTIP_CORNER_RADIUS: f64 = 6.0;
/// Largest accepted tooltip corner radius, in points.
pub const MAX_TOOLTIP_CORNER_RADIUS: f64 = 20.0;
/// Default floor for a Space label's width, in points.
pub const DEFAULT_WORKSPACE_LABEL_MIN_WIDTH: f64 = 24.0;
/// Largest accepted Space label width floor, in points.
pub const MAX_WORKSPACE_LABEL_MIN_WIDTH: f64 = 200.0;
/// Default ceiling for a Space label's width, in points.
pub const DEFAULT_WORKSPACE_LABEL_MAX_WIDTH: f64 = 120.0;
/// Largest accepted Space label width ceiling, in points.
pub const MAX_WORKSPACE_LABEL_MAX_WIDTH: f64 = 400.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum NotchSide {
    #[default]
    Balanced,
    Left,
    Right,
}

/// A retired `bar.*` value whose presence is accepted for compatibility but
/// whose contents have no meaning. Deserializing into `IgnoredAny` keeps the
/// old key from becoming an unknown-field error without retaining its value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DeprecatedBarValue;

impl<'de> Deserialize<'de> for DeprecatedBarValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        de::IgnoredAny::deserialize(deserializer).map(|_| Self)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // Independent user-facing visibility/style switches.
pub struct BarPreferences {
    /// Resolved from the observed menu bar, never from configuration: the Bar
    /// takes over the menu bar, so the band decides how tall it is.
    #[serde(skip)]
    pub height: f64,
    pub notch_side: NotchSide,
    /// Zero fits the icon to the available height and vertical padding.
    pub icon_size: f64,
    pub vertical_padding: f64,
    pub workspace_spacing: f64,
    pub window_spacing: f64,
    pub horizontal_padding: f64,
    pub background_color: String,
    pub border_color: String,
    pub border_width: f64,
    pub corner_radius: f64,
    pub show_shadow: bool,
    pub selection_color: String,
    pub active_workspace_color: String,
    pub show_focus_ring: bool,
    pub focus_ring_width: f64,
    pub show_workspace_labels: bool,
    pub label_font_size: f64,
    pub foreground_color: String,
    pub inactive_workspace_color: String,
    pub workspace_corner_radius: f64,
    pub show_mission_control: bool,
    pub show_desktop: bool,
    /// Slide the pill up out of the screen whenever the pointer leaves it,
    /// leaving only the 2pt sliver behind — the macOS Dock's autohide, but for
    /// a panel floating over the menu bar. Off means the pill stays up until
    /// the toggle (hotkey, or the sliver) puts it away. On by default: the
    /// Bar's resting state is the sliver, not the pill.
    pub auto_hide: bool,
    /// Bring the pill back on every Space switch and window-focus change, and
    /// put it away again after a few idle seconds. Only takes effect with
    /// `auto_hide` on (with it off the pill is already up). On by default:
    /// switching Spaces is exactly when the Bar is worth a glance.
    pub reveal_on_focus_change: bool,
    /// Collapse the Spaces macOS is not showing into a compact deck. Off by
    /// default: every Space shows what it holds.
    pub collapse_inactive_spaces: bool,
    /// Exposure step between the layers of a collapsed Space's deck, in points.
    /// The deck lane is `(layers - 1) * step + icon_size` wide. Default: 5,
    /// range 1-24. It changes what a collapsed Space draws, never a window.
    pub collapsed_icon_step: f64,
    /// Toolbar symbol size as a fraction of the button's own width. Default:
    /// 0.62, range 0.3-1.0. The symbol is never drawn below 11pt or above the
    /// button it sits in, so only the useful middle of the range has an effect.
    pub toolbar_icon_scale: f64,
    /// The wash drawn behind the icon under the pointer. Default: `#FFFFFF24`.
    pub hover_color: Color,
    /// Corner radius of that wash, in points. Default: 6, range 0-20.
    pub hover_corner_radius: f64,
    /// Scale a held press shrinks the icon to around its centre. Default: 0.86,
    /// range 0.5-1.0.
    pub press_scale: f64,
    /// How much of `selection_color`'s alpha the focus fill keeps. Default:
    /// 0.35, range 0-1. The focus outline and indicator keep the full colour.
    pub selection_fill_opacity: f64,
    /// Hover hold, in milliseconds, before the tooltip appears. Default: 300,
    /// range 0-5000. Zero shows it on the first frame the pointer rests.
    pub tooltip_delay_ms: u64,
    /// The tooltip panel's fill. Default: `#000000C7`.
    pub tooltip_background_color: Color,
    /// The tooltip's text colour. Default: `#FFFFFF`.
    pub tooltip_foreground_color: Color,
    /// Corner radius of the tooltip panel, in points. Default: 6, range 0-20.
    pub tooltip_corner_radius: f64,
    /// Narrowest a Space label may be, in points. Default: 24, range 0-200.
    /// This is also the width a label reserves before any text is measured.
    pub workspace_label_min_width: f64,
    /// Widest a Space label may be, in points. Default: 120, range 0-400, and
    /// it is never below `workspace_label_min_width`.
    pub workspace_label_max_width: f64,
    /// Retired floating-pill geometry from an older `init.lua`. The Bar's
    /// height now comes from the menu-bar band; the key is accepted but has no
    /// effect. Unknown `bar` keys still reject the whole candidate.
    #[serde(rename = "height")]
    pub(crate) _deprecated_height: DeprecatedBarValue,
    /// Retired Bar Handle geometry. See `_deprecated_height`.
    #[serde(rename = "handle_height")]
    pub(crate) _deprecated_handle_height: DeprecatedBarValue,
    /// Retired Bar Handle geometry. See `_deprecated_height`.
    #[serde(rename = "handle_radius")]
    pub(crate) _deprecated_handle_radius: DeprecatedBarValue,
    /// Retired menu-bar embedding switch. See `_deprecated_height`.
    #[serde(rename = "embed_in_menu_bar")]
    pub(crate) _deprecated_embed_in_menu_bar: DeprecatedBarValue,
    /// Retired pill placement input. See `_deprecated_height`.
    #[serde(rename = "top_offset")]
    pub(crate) _deprecated_top_offset: DeprecatedBarValue,
    /// Retired pill width cap. See `_deprecated_height`.
    #[serde(rename = "max_width")]
    pub(crate) _deprecated_max_width: DeprecatedBarValue,
    /// Retired pill inset. See `_deprecated_height`.
    #[serde(rename = "screen_padding")]
    pub(crate) _deprecated_screen_padding: DeprecatedBarValue,
    /// Retired named-workspace mapping. Space labels are always numeric now;
    /// the table is accepted for compatibility but never read.
    #[serde(rename = "workspace_labels")]
    pub(crate) _deprecated_workspace_labels: DeprecatedBarValue,
}

impl Default for BarPreferences {
    fn default() -> Self {
        Self {
            height: 0.0,
            notch_side: NotchSide::Balanced,
            icon_size: 0.0,
            vertical_padding: 3.0,
            workspace_spacing: 5.0,
            window_spacing: 3.0,
            horizontal_padding: 6.0,
            background_color: "#00000000".to_owned(),
            border_color: "#FFFFFF29".to_owned(),
            border_width: 0.0,
            corner_radius: 9.0,
            show_shadow: false,
            selection_color: "#0A84FFFF".to_owned(),
            active_workspace_color: "#0A84FF33".to_owned(),
            show_focus_ring: true,
            focus_ring_width: 2.0,
            show_workspace_labels: true,
            label_font_size: 11.0,
            foreground_color: "auto".to_owned(),
            inactive_workspace_color: "#80808026".to_owned(),
            workspace_corner_radius: 4.0,
            show_mission_control: true,
            show_desktop: true,
            auto_hide: true,
            reveal_on_focus_change: true,
            collapse_inactive_spaces: false,
            collapsed_icon_step: DEFAULT_COLLAPSED_ICON_STEP,
            toolbar_icon_scale: DEFAULT_TOOLBAR_ICON_SCALE,
            hover_color: default_color(DEFAULT_HOVER_COLOR),
            hover_corner_radius: DEFAULT_HOVER_CORNER_RADIUS,
            press_scale: DEFAULT_PRESS_SCALE,
            selection_fill_opacity: DEFAULT_SELECTION_FILL_OPACITY,
            tooltip_delay_ms: DEFAULT_TOOLTIP_DELAY_MS,
            tooltip_background_color: default_color(DEFAULT_TOOLTIP_BACKGROUND_COLOR),
            tooltip_foreground_color: default_color(DEFAULT_TOOLTIP_FOREGROUND_COLOR),
            tooltip_corner_radius: DEFAULT_TOOLTIP_CORNER_RADIUS,
            workspace_label_min_width: DEFAULT_WORKSPACE_LABEL_MIN_WIDTH,
            workspace_label_max_width: DEFAULT_WORKSPACE_LABEL_MAX_WIDTH,
            _deprecated_height: DeprecatedBarValue,
            _deprecated_handle_height: DeprecatedBarValue,
            _deprecated_handle_radius: DeprecatedBarValue,
            _deprecated_embed_in_menu_bar: DeprecatedBarValue,
            _deprecated_top_offset: DeprecatedBarValue,
            _deprecated_max_width: DeprecatedBarValue,
            _deprecated_screen_padding: DeprecatedBarValue,
            _deprecated_workspace_labels: DeprecatedBarValue,
        }
    }
}

impl BarPreferences {
    #[cfg(feature = "lua")]
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("icon_size", self.icon_size),
            ("vertical_padding", self.vertical_padding),
            ("horizontal_padding", self.horizontal_padding),
            ("workspace_spacing", self.workspace_spacing),
            ("window_spacing", self.window_spacing),
            ("border_width", self.border_width),
            ("corner_radius", self.corner_radius),
            ("focus_ring_width", self.focus_ring_width),
            ("label_font_size", self.label_font_size),
            ("workspace_corner_radius", self.workspace_corner_radius),
            ("collapsed_icon_step", self.collapsed_icon_step),
            ("toolbar_icon_scale", self.toolbar_icon_scale),
            ("hover_corner_radius", self.hover_corner_radius),
            ("press_scale", self.press_scale),
            ("selection_fill_opacity", self.selection_fill_opacity),
            ("tooltip_corner_radius", self.tooltip_corner_radius),
            ("workspace_label_min_width", self.workspace_label_min_width),
            ("workspace_label_max_width", self.workspace_label_max_width),
        ] {
            if !value.is_finite() {
                return Err(format!("bar.{name} must be finite"));
            }
        }
        // Ranges are rejected rather than clamped: a value the Bar cannot draw
        // is an editing mistake, and taking the previous configuration out of
        // service is the one outcome an operator can see.
        for (name, value, low, high) in [
            (
                "collapsed_icon_step",
                self.collapsed_icon_step,
                MIN_COLLAPSED_ICON_STEP,
                MAX_COLLAPSED_ICON_STEP,
            ),
            (
                "toolbar_icon_scale",
                self.toolbar_icon_scale,
                MIN_TOOLBAR_ICON_SCALE,
                MAX_TOOLBAR_ICON_SCALE,
            ),
            (
                "hover_corner_radius",
                self.hover_corner_radius,
                0.0,
                MAX_HOVER_CORNER_RADIUS,
            ),
            (
                "press_scale",
                self.press_scale,
                MIN_PRESS_SCALE,
                MAX_PRESS_SCALE,
            ),
            (
                "selection_fill_opacity",
                self.selection_fill_opacity,
                0.0,
                1.0,
            ),
            (
                "tooltip_corner_radius",
                self.tooltip_corner_radius,
                0.0,
                MAX_TOOLTIP_CORNER_RADIUS,
            ),
            (
                "workspace_label_min_width",
                self.workspace_label_min_width,
                0.0,
                MAX_WORKSPACE_LABEL_MIN_WIDTH,
            ),
            (
                "workspace_label_max_width",
                self.workspace_label_max_width,
                0.0,
                MAX_WORKSPACE_LABEL_MAX_WIDTH,
            ),
        ] {
            if !(low..=high).contains(&value) {
                return Err(format!("bar.{name} must be between {low} and {high}"));
            }
        }
        if self.tooltip_delay_ms > MAX_TOOLTIP_DELAY_MS {
            return Err(format!(
                "bar.tooltip_delay_ms must be between 0 and {MAX_TOOLTIP_DELAY_MS}"
            ));
        }
        if self.workspace_label_max_width < self.workspace_label_min_width {
            return Err(
                "bar.workspace_label_max_width must not be below bar.workspace_label_min_width"
                    .into(),
            );
        }
        Ok(())
    }

    /// Resolves the band height onto the preferences. The Bar is flush with the
    /// menu bar, so this is the only place its height comes from.
    #[must_use]
    pub fn for_menu_height(&self, menu_height: f64) -> Self {
        Self {
            height: menu_height.clamp(18.0, 64.0),
            ..self.clone()
        }
    }

    pub fn toolbar_width(&self) -> f64 {
        super::toolbar::width(self.show_mission_control, self.show_desktop)
    }

    #[must_use]
    pub fn metrics(&self) -> BarMetrics {
        let height = if self.height > 0.0 {
            self.height.clamp(18.0, 64.0)
        } else {
            24.0
        };
        let padding = self
            .vertical_padding
            .clamp(0.0, ((height - 12.0) / 2.0).max(0.0));
        let available_icon = (height - padding * 2.0).max(12.0);
        let icon_size = if self.icon_size > 0.0 {
            self.icon_size.clamp(12.0, available_icon)
        } else {
            available_icon.min(20.0)
        };
        BarMetrics {
            icon_size,
            icon_gap: self.window_spacing.clamp(0.0, 14.0),
            item_gap: self.workspace_spacing.clamp(2.0, 14.0),
            vertical_padding: (height - icon_size) / 2.0,
            horizontal_padding: self.horizontal_padding.clamp(4.0, 20.0),
            label_width: if self.show_workspace_labels {
                self.label_min_width()
            } else {
                0.0
            },
            collapsed_step: self.collapsed_step(),
            toolbar_width: self.toolbar_width(),
            collapse_inactive_spaces: self.collapse_inactive_spaces,
        }
    }

    /// The label width floor, clamped to the accepted range.
    pub(crate) fn label_min_width(&self) -> f64 {
        self.workspace_label_min_width
            .clamp(0.0, MAX_WORKSPACE_LABEL_MIN_WIDTH)
    }

    /// The label width ceiling, clamped to the accepted range and never below
    /// the floor: `f64::clamp` requires an ordered pair.
    pub(crate) fn label_max_width(&self) -> f64 {
        self.workspace_label_max_width
            .clamp(self.label_min_width(), MAX_WORKSPACE_LABEL_MAX_WIDTH)
    }

    /// The collapsed deck's exposure step, clamped to the accepted range.
    fn collapsed_step(&self) -> f64 {
        self.collapsed_icon_step
            .clamp(MIN_COLLAPSED_ICON_STEP, MAX_COLLAPSED_ICON_STEP)
    }

    #[must_use]
    pub fn workspace_label(ordinal: u32) -> String {
        (u64::from(ordinal) + 1).to_string()
    }

    #[must_use]
    pub fn workspace_label_width(&self, ordinal: u32) -> f64 {
        if !self.show_workspace_labels {
            return 0.0;
        }
        let characters = Self::workspace_label(ordinal).chars().count();
        (12.0
            + f64::from(u32::try_from(characters).unwrap_or(u32::MAX))
                * self.label_font_size.clamp(8.0, 20.0)
                * 0.64)
            .clamp(self.label_min_width(), self.label_max_width())
    }

    #[must_use]
    pub fn rgba(value: &str, fallback: [f64; 4]) -> [f64; 4] {
        Color::parse_hex(value).map_or(fallback, |color| color.rgba_array())
    }
}

/// A default colour spelled the way configuration spells it. A default that
/// cannot be parsed is a compile-time typo, so it falls back to transparent
/// rather than panicking in `Default`.
fn default_color(spelling: &str) -> Color {
    Color::parse_hex(spelling).unwrap_or(Color::TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::parse_hex_color;

    #[test]
    fn the_menu_bar_decides_the_height_and_the_content_still_fits() {
        for menu_height in [22.0, 24.0, 34.0, 37.0, 64.0] {
            for requested in [0.0, 18.0, 200.0] {
                let preferences = BarPreferences {
                    height: requested,
                    icon_size: 100.0,
                    ..Default::default()
                }
                .for_menu_height(menu_height);
                let metrics = preferences.metrics();
                assert!(
                    (preferences.height - menu_height.clamp(18.0, 64.0)).abs() < f64::EPSILON,
                    "configuration cannot override the band"
                );
                assert!(
                    (metrics.icon_size + 2.0 * metrics.vertical_padding - preferences.height).abs()
                        < f64::EPSILON
                );
            }
        }
    }

    #[test]
    fn smaller_icons_are_centered_without_changing_bar_height() {
        let preferences = BarPreferences {
            icon_size: 12.0,
            ..Default::default()
        }
        .for_menu_height(37.0);
        let metrics = preferences.metrics();
        assert!((metrics.icon_size - 12.0).abs() < f64::EPSILON);
        assert!((metrics.vertical_padding - 12.5).abs() < f64::EPSILON);
        let automatic = BarPreferences::default().for_menu_height(37.0).metrics();
        assert!(automatic.icon_size <= 20.0);
        assert!(
            (automatic.icon_size + automatic.vertical_padding * 2.0 - 37.0).abs() < f64::EPSILON
        );
    }

    #[test]
    fn parses_rgb_and_rgba_colors() {
        assert_eq!(parse_hex_color("#FF8000"), Some((0xFF, 0x80, 0x00, 0xFF)));
        assert_eq!(parse_hex_color("00000080"), Some((0x00, 0x00, 0x00, 0x80)));
        assert_eq!(parse_hex_color("broken"), None);
    }

    #[test]
    fn workspace_labels_are_one_based_numeric_identifiers() {
        assert_eq!(BarPreferences::workspace_label(0), "1");
        assert_eq!(BarPreferences::workspace_label(9), "10");
        assert_eq!(BarPreferences::workspace_label(u32::MAX), "4294967296");
    }

    #[test]
    fn inactive_spaces_show_their_windows_unless_collapsing_is_asked_for() {
        let default = BarPreferences::default();
        assert!(
            !default.collapse_inactive_spaces,
            "the compact deck is opt-in"
        );
        assert!(!default.metrics().collapse_inactive_spaces);
        let collapsed: BarPreferences =
            serde_json::from_str(r#"{"collapse_inactive_spaces": true}"#).unwrap();
        assert!(collapsed.collapse_inactive_spaces);
        assert!(collapsed.metrics().collapse_inactive_spaces);
    }

    #[test]
    fn label_visibility_defaults_on_and_can_be_disabled() {
        assert!(
            serde_json::from_str::<BarPreferences>("{}")
                .unwrap()
                .show_workspace_labels
        );
        let prefs: BarPreferences =
            serde_json::from_str(r#"{"show_workspace_labels": false}"#).unwrap();
        assert!(!prefs.show_workspace_labels);
        assert!(prefs.workspace_label_width(0).abs() < f64::EPSILON);
        assert!(prefs.metrics().label_width.abs() < f64::EPSILON);
        assert_eq!(BarPreferences::workspace_label(0), "1");
    }

    fn fine(left: f64, right: f64) -> bool {
        (left - right).abs() < 1e-9
    }

    #[test]
    fn appearance_defaults_reproduce_the_shipped_bar() {
        let prefs = BarPreferences::default();
        // The defaults are the constants the drawing code used to hard-code, so
        // an untouched configuration draws the same Bar it always did.
        assert!(fine(prefs.collapsed_icon_step, 5.0));
        assert!(fine(prefs.toolbar_icon_scale, 0.62));
        assert_eq!(prefs.hover_color, Color::from_u8(0xFF, 0xFF, 0xFF, 0x24));
        assert!(fine(prefs.hover_corner_radius, 6.0));
        assert!(fine(prefs.press_scale, 0.86));
        assert!(fine(prefs.selection_fill_opacity, 0.35));
        assert_eq!(prefs.tooltip_delay_ms, 300, "the shipped hover hold");
        assert_eq!(
            prefs.tooltip_background_color,
            Color::from_u8(0x00, 0x00, 0x00, 0xC7)
        );
        assert_eq!(
            prefs.tooltip_foreground_color,
            Color::from_u8(0xFF, 0xFF, 0xFF, 0xFF)
        );
        assert!(fine(prefs.tooltip_corner_radius, 6.0));
        assert!(fine(prefs.workspace_label_min_width, 24.0));
        assert!(fine(prefs.workspace_label_max_width, 120.0));
        // The 8-bit defaults are the closest spelling of the old fractional
        // alphas: the hover wash was 14% white and the tooltip 78% black.
        assert!(fine(prefs.hover_color.a, 36.0 / 255.0));
        assert!(fine(
            prefs.tooltip_background_color.a,
            0.780_392_156_862_745_1
        ));
    }

    #[test]
    fn metrics_carry_the_layout_inputs_and_leave_drawing_to_preferences() {
        let prefs = BarPreferences {
            collapsed_icon_step: 9.0,
            toolbar_icon_scale: 0.8,
            ..BarPreferences::default()
        };
        let metrics = prefs.metrics();
        assert!(fine(metrics.collapsed_step, 9.0));
        assert!(fine(prefs.toolbar_icon_scale, 0.8));
        let defaults = BarPreferences::default().metrics();
        assert!(fine(defaults.collapsed_step, 5.0));
        assert!(fine(BarPreferences::default().toolbar_icon_scale, 0.62));
    }

    #[test]
    fn label_width_bounds_move_with_configuration_and_never_cross() {
        let narrow = BarPreferences {
            workspace_label_min_width: 10.0,
            workspace_label_max_width: 10.0,
            ..BarPreferences::default()
        };
        assert!(fine(narrow.metrics().label_width, 10.0));
        assert!(fine(narrow.workspace_label_width(0), 10.0));
        // Every ordinal clamps to the ceiling too, not only the floor.
        let wide = BarPreferences {
            workspace_label_min_width: 24.0,
            workspace_label_max_width: 30.0,
            ..BarPreferences::default()
        };
        for ordinal in 0..40 {
            let width = wide.workspace_label_width(ordinal);
            assert!((24.0..=30.0).contains(&width), "{ordinal}: {width}");
        }
        // A ceiling below the floor collapses onto the floor instead of
        // panicking inside `f64::clamp`.
        let inverted = BarPreferences {
            workspace_label_min_width: 40.0,
            workspace_label_max_width: 10.0,
            ..BarPreferences::default()
        };
        assert!(fine(inverted.label_max_width(), 40.0));
        assert!(fine(inverted.workspace_label_width(0), 40.0));
    }

    #[test]
    fn colors_are_parsed_once_and_a_malformed_one_rejects_the_table() {
        let parsed: BarPreferences = serde_json::from_str(
            r##"{
                "hover_color": "#11223380",
                "tooltip_background_color": "#112233",
                "tooltip_foreground_color": "#AABBCC"
            }"##,
        )
        .unwrap();
        assert_eq!(parsed.hover_color, Color::from_u8(0x11, 0x22, 0x33, 0x80));
        assert_eq!(
            parsed.tooltip_background_color,
            Color::from_u8(0x11, 0x22, 0x33, 0xFF)
        );
        for field in [
            "hover_color",
            "tooltip_background_color",
            "tooltip_foreground_color",
        ] {
            for value in ["\"nope\"", "\"#12345\"", "5", "true"] {
                let json = format!(r#"{{"{field}": {value}}}"#);
                assert!(
                    serde_json::from_str::<BarPreferences>(&json).is_err(),
                    "{json} must be rejected, not silently defaulted"
                );
            }
        }
    }

    #[test]
    fn appearance_ranges_reject_a_whole_configuration() {
        let valid = BarPreferences::default();
        assert!(valid.validate().is_ok());
        for invalid in [
            BarPreferences {
                collapsed_icon_step: 0.5,
                ..valid.clone()
            },
            BarPreferences {
                collapsed_icon_step: 30.0,
                ..valid.clone()
            },
            BarPreferences {
                toolbar_icon_scale: 0.2,
                ..valid.clone()
            },
            BarPreferences {
                toolbar_icon_scale: 1.5,
                ..valid.clone()
            },
            BarPreferences {
                hover_corner_radius: -1.0,
                ..valid.clone()
            },
            BarPreferences {
                hover_corner_radius: 21.0,
                ..valid.clone()
            },
            BarPreferences {
                press_scale: 0.4,
                ..valid.clone()
            },
            BarPreferences {
                press_scale: 1.2,
                ..valid.clone()
            },
            BarPreferences {
                selection_fill_opacity: -0.1,
                ..valid.clone()
            },
            BarPreferences {
                selection_fill_opacity: 1.1,
                ..valid.clone()
            },
            BarPreferences {
                tooltip_delay_ms: 5001,
                ..valid.clone()
            },
            BarPreferences {
                tooltip_corner_radius: 21.0,
                ..valid.clone()
            },
            BarPreferences {
                workspace_label_min_width: 20.0,
                workspace_label_max_width: 10.0,
                ..valid.clone()
            },
            BarPreferences {
                collapsed_icon_step: f64::NAN,
                ..valid.clone()
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?} must be rejected");
        }
        // Zero is a real value on both ends of the ranges that allow it: an
        // immediate tooltip, a square wash and a solid focus fill.
        let edges = BarPreferences {
            tooltip_delay_ms: 0,
            hover_corner_radius: 0.0,
            tooltip_corner_radius: 0.0,
            selection_fill_opacity: 1.0,
            toolbar_icon_scale: 1.0,
            press_scale: 1.0,
            ..valid
        };
        assert!(edges.validate().is_ok());
    }

    #[test]
    fn legacy_custom_names_never_replace_numeric_space_identifiers() {
        let prefs: BarPreferences =
            serde_json::from_str(r#"{"workspace_labels": {"1": "A", "2": "B"}}"#).unwrap();
        assert_eq!(prefs, BarPreferences::default());
        assert_eq!(
            (0..4)
                .map(BarPreferences::workspace_label)
                .collect::<Vec<_>>(),
            vec!["1", "2", "3", "4"]
        );
    }

    #[test]
    fn deprecated_bar_geometry_is_explicit_but_unknown_keys_are_rejected() {
        let deprecated: BarPreferences = serde_json::from_str(
            r#"{
                "height": "forty",
                "handle_height": [12],
                "handle_radius": {"old": true},
                "embed_in_menu_bar": false,
                "top_offset": 8,
                "max_width": 900,
                "screen_padding": 20,
                "workspace_labels": {"1": "A"}
            }"#,
        )
        .unwrap();
        assert_eq!(deprecated, BarPreferences::default());

        let error = serde_json::from_str::<BarPreferences>(r#"{"toolbar_icon_scal": 0.8}"#)
            .expect_err("a misspelled new key must not silently use its default");
        assert!(
            error
                .to_string()
                .contains("unknown field `toolbar_icon_scal`"),
            "{error}"
        );
    }
}
