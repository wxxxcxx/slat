use super::{InnerConfig, MainOptions};

impl InnerConfig {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.bar.validate()?;
        self.column_tabs.validate()?;
        self.options.validate()?;
        if let Some(swipe) = &self.swipe {
            finite_fields(
                "swipe",
                &[
                    ("sensitivity", swipe.sensitivity),
                    ("deceleration", swipe.deceleration),
                ],
            )?;
        }
        if let Some(windows) = &self.windows {
            for (name, window) in windows {
                finite_fields(&format!("windows.{name}"), &[("width", window.width)])?;
            }
        }
        Ok(())
    }
}

impl MainOptions {
    fn validate(&self) -> Result<(), String> {
        finite_fields(
            "options",
            &[
                ("animation_speed", self.animation_speed),
                ("sliver_height", self.sliver_height),
                ("swipe_sensitivity", self.swipe_sensitivity),
                ("swipe_deceleration", self.swipe_deceleration),
            ],
        )?;
        if let Some(threshold) = self.tabs_scroll_threshold {
            if !threshold.is_finite() {
                return Err("spool.setup: options.tabs_scroll_threshold must be finite".into());
            }
            if threshold <= 0.0 {
                return Err(
                    "spool.setup: options.tabs_scroll_threshold must be greater than zero".into(),
                );
            }
        }
        for (index, ratio) in self.preset_column_widths.iter().copied().enumerate() {
            if !ratio.is_finite() {
                return Err(format!(
                    "spool.setup: options.preset_column_widths[{}] must be finite",
                    index + 1
                ));
            }
        }
        Ok(())
    }
}

fn finite_fields(path: &str, fields: &[(&str, Option<f64>)]) -> Result<(), String> {
    for (name, value) in fields {
        if value.is_some_and(|value| !value.is_finite()) {
            return Err(format!("spool.setup: {path}.{name} must be finite"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column_tabs::ColumnDefaultMode;

    #[test]
    fn every_column_default_mode_is_valid_configuration() {
        for column_default_mode in [
            ColumnDefaultMode::Auto,
            ColumnDefaultMode::Stack,
            ColumnDefaultMode::Tabs,
        ] {
            let options = MainOptions {
                column_default_mode: Some(column_default_mode),
                ..MainOptions::default()
            };
            assert!(options.validate().is_ok());
        }
    }
}
