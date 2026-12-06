use super::document::{SUPPORTED_SCHEMA_VERSION, Validator};
use crate::ConfigError;
use crate::ConfigWarning;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan, ValueKind, field_path};

impl Validator<'_> {
    pub(super) fn root_object<'v>(
        &self,
        root: &'v ConfigValue,
    ) -> Result<&'v [ObjectEntry], ConfigError> {
        match &root.kind {
            ValueKind::Object(entries) => Ok(entries),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                root,
                "",
                format!(
                    "expected an object at the config root, found {}",
                    root.type_name()
                ),
            )),
        }
    }

    /// A missing field and an explicit `null` both mean "use the default".
    pub(super) fn field<'v>(entries: &'v [ObjectEntry], name: &str) -> Option<&'v ConfigValue> {
        entries
            .iter()
            .find(|entry| entry.key == name)
            .map(|entry| &entry.value)
            .filter(|value| !matches!(value.kind, ValueKind::Null))
    }

    pub(super) fn error(
        &self,
        span: Option<SourceSpan>,
        path: &str,
        message: impl AsRef<str>,
    ) -> ConfigError {
        let label = if path.is_empty() { "config" } else { path };
        match span {
            Some(span) => ConfigError::new(format!(
                "{}: {label}: {}",
                self.position(span),
                message.as_ref()
            )),
            None => ConfigError::new(format!(
                "{}: {label}: {}",
                self.source_name,
                message.as_ref()
            )),
        }
    }

    pub(super) fn value_error(
        &self,
        value: &ConfigValue,
        path: &str,
        message: impl AsRef<str>,
    ) -> ConfigError {
        self.error(value.span, path, message)
    }

    /// Record one warning for every entry of `entries` whose key is not in
    /// `known`. Unknown keys are ignored, so a leftover or misspelled key
    /// never reverts the whole document (GLOSSARY: Unknown Config Key).
    pub(super) fn warn_unknown_keys(&self, entries: &[ObjectEntry], path: &str, known: &[&str]) {
        for entry in entries {
            if !known.contains(&entry.key.as_str()) {
                self.warnings.borrow_mut().push(ConfigWarning::new(
                    field_path(path, &entry.key),
                    self.source_name,
                    entry.key_span.map(|span| (span.line, span.column)),
                ));
            }
        }
    }

    fn position(&self, span: SourceSpan) -> String {
        format!("{}:{}:{}", self.source_name, span.line, span.column)
    }

    pub(super) fn object<'v>(
        &self,
        value: &'v ConfigValue,
        path: &str,
    ) -> Result<&'v [ObjectEntry], ConfigError> {
        match &value.kind {
            ValueKind::Object(entries) => Ok(entries),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected an object, found {}", value.type_name()),
            )),
        }
    }

    pub(super) fn array<'v>(
        &self,
        value: &'v ConfigValue,
        path: &str,
    ) -> Result<&'v [ConfigValue], ConfigError> {
        match &value.kind {
            ValueKind::Array(values) => Ok(values),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected an array, found {}", value.type_name()),
            )),
        }
    }

    pub(super) fn bool(&self, value: &ConfigValue, path: &str) -> Result<bool, ConfigError> {
        match value.kind {
            ValueKind::Bool(value) => Ok(value),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a boolean, found {}", value.type_name()),
            )),
        }
    }

    pub(super) fn number(&self, value: &ConfigValue, path: &str) -> Result<f64, ConfigError> {
        match value.kind {
            ValueKind::Number(value) => Ok(value),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a number, found {}", value.type_name()),
            )),
        }
    }

    pub(super) fn non_negative_number(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<f64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number < 0.0 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a finite number greater than or equal to zero, found {number}"),
            ));
        }
        Ok(number)
    }

    pub(super) fn positive_number(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<f64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number <= 0.0 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a finite number greater than zero, found {number}"),
            ));
        }
        Ok(number)
    }

    /// A whole number at or above zero, for counts and durations.
    pub(super) fn non_negative_whole_number(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<u32, ConfigError> {
        let number = self.whole_number(value, path)?;
        u32::try_from(number).map_err(|_| {
            self.value_error(
                value,
                path,
                format!("expected a non-negative whole number, found {number}"),
            )
        })
    }

    /// A number in the closed `0..=1` interval. The range is refused instead of
    /// clamped: a typo must not silently become a fully opaque halo.
    pub(super) fn unit_interval_number(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<f64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || !(0.0..=1.0).contains(&number) {
            return Err(self.value_error(
                value,
                path,
                format!("expected a number between 0 and 1, found {number}"),
            ));
        }
        Ok(number)
    }

    pub(super) fn whole_number(&self, value: &ConfigValue, path: &str) -> Result<i64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number.fract() != 0.0 || number.abs() >= i64::MAX as f64 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a whole number, found {number}"),
            ));
        }
        Ok(number as i64)
    }

    pub(super) fn string(&self, value: &ConfigValue, path: &str) -> Result<String, ConfigError> {
        match &value.kind {
            ValueKind::String(value) => Ok(value.clone()),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a string, found {}", value.type_name()),
            )),
        }
    }

    pub(super) fn schema_version(&self, entries: &[ObjectEntry]) -> Result<(), ConfigError> {
        let Some(value) = Self::field(entries, "schemaVersion") else {
            return Ok(());
        };
        let version = self.whole_number(value, "schemaVersion")?;
        if version != SUPPORTED_SCHEMA_VERSION {
            return Err(self.value_error(
                value,
                "schemaVersion",
                format!(
                    "version {version} is not supported; this build reads schemaVersion {SUPPORTED_SCHEMA_VERSION}"
                ),
            ));
        }
        Ok(())
    }

    pub(super) fn required_string(
        &self,
        item: &ConfigValue,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<String, ConfigError> {
        let Some(value) = Self::field(entries, name) else {
            return Err(self.error(
                item.span,
                &field_path(parent, name),
                "is missing, expected a string",
            ));
        };
        self.string(value, &field_path(parent, name))
    }

    pub(super) fn optional_string(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<String>, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.string(value, &field_path(parent, name)).map(Some),
            None => Ok(None),
        }
    }

    pub(super) fn optional_bool(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<bool>, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.bool(value, &field_path(parent, name)).map(Some),
            None => Ok(None),
        }
    }

    pub(super) fn optional_index(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<usize>, ConfigError> {
        let Some(value) = Self::field(entries, name) else {
            return Ok(None);
        };
        let path = field_path(parent, name);
        let number = self.whole_number(value, &path)?;
        let index = usize::try_from(number)
            .ok()
            .filter(|index| *index > 0)
            .ok_or_else(|| {
                self.value_error(
                    value,
                    &path,
                    format!("expected an integer of 1 or greater, found {number}"),
                )
            })?;
        Ok(Some(index))
    }
}
