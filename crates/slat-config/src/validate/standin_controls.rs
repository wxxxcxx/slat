//! `standinControls` validation: the controls and hover-band switch.

use super::document::Validator;
use crate::ConfigError;
use crate::value::{ConfigValue, field_path};
use slat_platform_api::legacy::StandInControlsConfig;

impl Validator<'_> {
    pub(super) fn standin_controls(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: StandInControlsConfig,
    ) -> Result<StandInControlsConfig, ConfigError> {
        let entries = self.object(value, path)?;
        // The whole-snapshot blur was removed in Item 202. An older config
        // carrying `blur` still loads: the unknown-key warning names it and
        // the rest of the table applies normally.
        self.warn_unknown_keys(entries, path, &["enabled"]);
        let enabled = match Self::field(entries, "enabled") {
            Some(value) => self.bool(value, &field_path(path, "enabled"))?,
            None => built_in.enabled,
        };
        Ok(StandInControlsConfig { enabled })
    }
}
