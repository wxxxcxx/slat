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
        if self.window_width_presets.is_empty() {
            return Err("spool.setup: options.window_width_presets must not be empty".into());
        }
        for (index, ratio) in self.window_width_presets.iter().copied().enumerate() {
            if !ratio.is_finite() || ratio <= 0.0 {
                return Err(format!(
                    "spool.setup: options.window_width_presets[{}] must be positive and finite",
                    index + 1
                ));
            }
            if index > 0 && ratio <= self.window_width_presets[index - 1] {
                return Err(format!(
                    "spool.setup: options.window_width_presets must be strictly increasing (entry {})",
                    index + 1
                ));
            }
        }
        if let Some(step) = self.window_resize_step
            && (!step.is_finite() || step <= 0.0)
        {
            return Err(
                "spool.setup: options.window_resize_step must be positive and finite".into(),
            );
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
    fn window_width_presets_and_resize_step_are_validated() {
        let valid = MainOptions {
            window_width_presets: vec![0.25, 0.5, 1.0, 2.0],
            window_resize_step: Some(0.1),
            ..MainOptions::default()
        };
        assert!(valid.validate().is_ok());

        for options in [
            MainOptions {
                window_width_presets: Vec::new(),
                ..valid.clone()
            },
            MainOptions {
                window_width_presets: vec![0.5, 0.5],
                ..valid.clone()
            },
            MainOptions {
                window_width_presets: vec![0.5, 0.25],
                ..valid.clone()
            },
            MainOptions {
                window_width_presets: vec![0.0, 0.5],
                ..valid.clone()
            },
            MainOptions {
                window_width_presets: vec![0.5, f64::NAN],
                ..valid.clone()
            },
            MainOptions {
                window_width_presets: vec![0.5, f64::INFINITY],
                ..valid.clone()
            },
            MainOptions {
                window_resize_step: Some(0.0),
                ..valid.clone()
            },
            MainOptions {
                window_resize_step: Some(f64::NAN),
                ..valid.clone()
            },
            MainOptions {
                window_resize_step: Some(f64::INFINITY),
                ..valid.clone()
            },
            MainOptions {
                window_resize_step: Some(-0.1),
                ..valid.clone()
            },
        ] {
            assert!(options.validate().is_err());
        }
    }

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
