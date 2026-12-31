//! The Toast config: `enabled`, `durationMs`, `position`, `shadow`, `stroke`.
//!
//! Split out of `layout` so the validator stays within the file-length guard;
//! the behaviour is unchanged: one object, unknown keys warn, and every value
//! error names the exact field path.

use super::document::Validator;
use super::layout::parse_backdrop_color;
use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, field_path};
use slat_platform_api::legacy::{ToastConfig, ToastPosition, ToastStrokeConfig};

impl Validator<'_> {
    /// `toast = { enabled, durationMs, position, shadow, stroke }`.
    /// `position` has exactly one legal value this build: `"top"`. A future
    /// ticket may add `center` and `bottom`; accepting them now would silently
    /// draw at the wrong edge. `stroke` is a table of `{ color, width }`; a
    /// zero width keeps the border off.
    pub(super) fn toast(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: ToastConfig,
    ) -> Result<ToastConfig, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(
            entries,
            path,
            &["enabled", "durationMs", "position", "shadow", "stroke"],
        );
        let position = match Self::field(entries, "position") {
            Some(value) => {
                let position_path = field_path(path, "position");
                let text = self.string(value, &position_path)?;
                ToastPosition::parse(&text).ok_or_else(|| {
                    self.value_error(
                        value,
                        &position_path,
                        format!(
                            "expected \"top-left\", \"top-center\", \"top-right\", \"center\", \
                             \"bottom-left\", \"bottom-center\" or \"bottom-right\", found \"{text}\""
                        ),
                    )
                })?
            }
            None => built_in.position,
        };
        let duration_ms = match Self::field(entries, "durationMs") {
            Some(value) => {
                let duration_path = field_path(path, "durationMs");
                let number = self.whole_number(value, &duration_path)?;
                u32::try_from(number).map_err(|_| {
                    self.value_error(
                        value,
                        &duration_path,
                        format!("expected a non-negative whole number, found {number}"),
                    )
                })?
            }
            None => built_in.duration_ms,
        };
        Ok(ToastConfig {
            enabled: match Self::field(entries, "enabled") {
                Some(value) => self.bool(value, &field_path(path, "enabled"))?,
                None => built_in.enabled,
            },
            duration_ms,
            position,
            shadow: match Self::field(entries, "shadow") {
                Some(value) => self.bool(value, &field_path(path, "shadow"))?,
                None => built_in.shadow,
            },
            stroke: self.toast_stroke(entries, path, built_in.stroke)?,
        })
    }

    /// `stroke = { color, width }`. `color` accepts the same forms as the
    /// focus ring (minus `"none"`: use `width = 0` to hide a border).
    fn toast_stroke(
        &self,
        entries: &[ObjectEntry],
        parent: &str,
        built_in: ToastStrokeConfig,
    ) -> Result<ToastStrokeConfig, ConfigError> {
        let Some(value) = Self::field(entries, "stroke") else {
            return Ok(built_in);
        };
        let path = field_path(parent, "stroke");
        let stroke = self.object(value, &path)?;
        self.warn_unknown_keys(stroke, &path, &["color", "width"]);
        let color = match Self::field(stroke, "color") {
            Some(value) => {
                let color_path = field_path(&path, "color");
                let text = self.string(value, &color_path)?;
                parse_backdrop_color(&text)
                .filter(|color| !color.is_none())
                .ok_or_else(|| {
                    self.value_error(
                        value,
                        &color_path,
                        format!(
                            "expected \"white\", \"label\", \"accent\", #RRGGBB or #RRGGBBAA, found \"{text}\""
                        ),
                    )
                })?
            }
            None => built_in.color,
        };
        let width = match Self::field(stroke, "width") {
            Some(value) => self.non_negative_number(value, &field_path(&path, "width"))?,
            None => built_in.width,
        };
        Ok(ToastStrokeConfig { color, width })
    }
}
