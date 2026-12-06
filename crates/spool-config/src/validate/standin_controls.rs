//! `standinControls` validation: the controls switch, the band switch, and the
//! snapshot's blur radius (Item #159).

use super::document::Validator;
use crate::ConfigError;
use crate::value::{ConfigValue, ValueKind, field_path};
use spool_domain::{STANDIN_BLUR_RADIUS_MAX, StandInControlsConfig};

impl Validator<'_> {
    pub(super) fn standin_controls(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: StandInControlsConfig,
    ) -> Result<StandInControlsConfig, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(entries, path, &["enabled", "blur"]);
        let enabled = match Self::field(entries, "enabled") {
            Some(value) => self.bool(value, &field_path(path, "enabled"))?,
            None => built_in.enabled,
        };
        let (blur, blur_radius) = match Self::field(entries, "blur") {
            Some(value) => {
                let blur_path = field_path(path, "blur");
                self.snapshot_blur_switch(value, &blur_path, built_in)?
            }
            None => (built_in.blur, built_in.blur_radius),
        };
        Ok(StandInControlsConfig {
            enabled,
            blur,
            blur_radius,
        })
    }

    /// `blur` accepts a boolean (the historical form, and the one every
    /// existing config uses) or an object `{ enabled, radius }` whose radius is
    /// the snapshot's blur strength in points.
    ///
    /// A boolean keeps the meaning it always had: `false` keeps the buttons but
    /// leaves the snapshot's lights visible *and* leaves the picture unblurred.
    /// The object form splits those two: `enabled` is the band switch, `radius`
    /// is how soft the snapshot is. A radius is clamped at
    /// [`STANDIN_BLUR_RADIUS_MAX`]; a negative or non-finite radius is a value
    /// error, not a clamp.
    fn snapshot_blur_switch(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: StandInControlsConfig,
    ) -> Result<(bool, f64), ConfigError> {
        match &value.kind {
            ValueKind::Bool(enabled) => Ok(if *enabled {
                (true, built_in.blur_radius)
            } else {
                (false, 0.0)
            }),
            ValueKind::Object(_) | ValueKind::EmptyTable => {
                let entries = self.object(value, path)?;
                self.warn_unknown_keys(entries, path, &["enabled", "radius"]);
                let enabled = match Self::field(entries, "enabled") {
                    Some(value) => self.bool(value, &field_path(path, "enabled"))?,
                    None => built_in.blur,
                };
                let radius = match Self::field(entries, "radius") {
                    Some(value) => {
                        let radius_path = field_path(path, "radius");
                        let radius = self.number(value, &radius_path)?;
                        if !radius.is_finite() || radius < 0.0 {
                            return Err(self.value_error(
                                value,
                                &radius_path,
                                format!(
                                    "expected a finite radius from 0 through \
                                     {STANDIN_BLUR_RADIUS_MAX}, found {radius}"
                                ),
                            ));
                        }
                        radius.min(STANDIN_BLUR_RADIUS_MAX)
                    }
                    None => built_in.blur_radius,
                };
                Ok((enabled, radius))
            }
            _ => Err(self.value_error(
                value,
                path,
                format!(
                    "expected a boolean or an object {{ enabled, radius }}, found {}",
                    value.type_name()
                ),
            )),
        }
    }
}
