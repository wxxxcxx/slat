//! TOML front-end: bytes to the canonical `ConfigValue` tree.
//!
//! `toml_edit` keeps byte spans for every key and value, so validation errors
//! can be reported as `file:line:col` exactly like the JSON front-end. TOML
//! has no null, and its date/time and non-finite float types have no canonical
//! counterpart, so those are rejected here instead of reaching the validator.

use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan};
use std::ops::Range;
use toml_edit::{Document, InlineTable, Item, Table, Value};

pub(crate) fn parse_toml(source: &str, source_name: &str) -> Result<ConfigValue, ConfigError> {
    // Keep the immutable document: `DocumentMut` despawns every node.
    let document = Document::parse(source)
        .map_err(|error| parse_error(source, source_name, error.span(), error.message()))?;
    Converter {
        source,
        source_name,
    }
    .table(document.as_table(), None)
}

struct Converter<'a> {
    source: &'a str,
    source_name: &'a str,
}

impl Converter<'_> {
    fn table(
        &self,
        table: &Table,
        fallback: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        let span = table
            .span()
            .map(|span| self.span_at(span.start))
            .or(fallback);
        let mut entries = Vec::with_capacity(table.len());
        for (key, item) in table.iter() {
            let key_span = table
                .key(key)
                .and_then(|key| key.span())
                .map(|span| self.span_at(span.start));
            entries.push(ObjectEntry {
                key: key.to_owned(),
                key_span,
                value: self.item(item, key_span)?,
            });
        }
        Ok(ConfigValue::object(entries, span))
    }

    fn inline_table(
        &self,
        table: &InlineTable,
        fallback: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        let span = table
            .span()
            .map(|span| self.span_at(span.start))
            .or(fallback);
        let mut entries = Vec::with_capacity(table.len());
        for (key, value) in table.iter() {
            let key_span = table
                .key(key)
                .and_then(|key| key.span())
                .map(|span| self.span_at(span.start));
            entries.push(ObjectEntry {
                key: key.to_owned(),
                key_span,
                value: self.value(value, key_span)?,
            });
        }
        Ok(ConfigValue::object(entries, span))
    }

    fn item(&self, item: &Item, fallback: Option<SourceSpan>) -> Result<ConfigValue, ConfigError> {
        match item {
            Item::Value(value) => self.value(value, fallback),
            Item::Table(table) => self.table(table, fallback),
            Item::ArrayOfTables(tables) => {
                let span = item
                    .span()
                    .map(|span| self.span_at(span.start))
                    .or(fallback);
                let mut values = Vec::with_capacity(tables.len());
                for table in tables.iter() {
                    values.push(self.table(table, span)?);
                }
                Ok(ConfigValue::array(values, span))
            }
            Item::None => Err(self.error_at(
                fallback,
                "a TOML entry has no value; the canonical config document does not allow empty entries",
            )),
        }
    }

    fn value(
        &self,
        value: &Value,
        fallback: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        let span = value
            .span()
            .map(|span| self.span_at(span.start))
            .or(fallback);
        match value {
            Value::String(value) => Ok(ConfigValue::string(value.value().to_owned(), span)),
            Value::Integer(value) => Ok(ConfigValue::number(*value.value() as f64, span)),
            Value::Float(value) => {
                let number = *value.value();
                if !number.is_finite() {
                    return Err(self.error_at(
                        span,
                        "numbers must be finite; TOML inf and nan are not supported by the config schema",
                    ));
                }
                Ok(ConfigValue::number(number, span))
            }
            Value::Boolean(value) => Ok(ConfigValue::bool(*value.value(), span)),
            Value::Datetime(value) => Err(self.error_at(
                span,
                format!(
                    "TOML date and time values are not supported (found {}); the config schema has no date type",
                    value.value()
                ),
            )),
            Value::Array(values) => {
                let mut converted = Vec::with_capacity(values.len());
                for value in values.iter() {
                    converted.push(self.value(value, None)?);
                }
                Ok(ConfigValue::array(converted, span))
            }
            Value::InlineTable(table) => self.inline_table(table, span),
        }
    }

    fn span_at(&self, offset: usize) -> SourceSpan {
        let offset = offset.min(self.source.len());
        let line_start = self.source[..offset]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        SourceSpan {
            line: self.source[..offset].matches('\n').count() + 1,
            column: self.source[line_start..offset].chars().count() + 1,
        }
    }

    fn error_at(&self, span: Option<SourceSpan>, message: impl AsRef<str>) -> ConfigError {
        match span {
            Some(span) => ConfigError::new(format!(
                "{}:{}:{}: {}",
                self.source_name,
                span.line,
                span.column,
                message.as_ref()
            )),
            None => ConfigError::new(format!("{}: {}", self.source_name, message.as_ref())),
        }
    }
}

fn parse_error(
    source: &str,
    source_name: &str,
    span: Option<Range<usize>>,
    message: &str,
) -> ConfigError {
    match span {
        Some(span) => {
            let line_start = source[..span.start.min(source.len())]
                .rfind('\n')
                .map_or(0, |newline| newline + 1);
            let line = source[..span.start.min(source.len())].matches('\n').count() + 1;
            let column = source[line_start..span.start.min(source.len())]
                .chars()
                .count()
                + 1;
            ConfigError::new(format!("{source_name}:{line}:{column}: {message}"))
        }
        None => ConfigError::new(format!("{source_name}: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_toml;
    use crate::value::ValueKind;

    #[test]
    fn parses_tables_inline_tables_arrays_and_arrays_of_tables() {
        let value = parse_toml(
            r#"
containerPadding = 12.5
spacePadding = { top = 4, bottom = 6 }
keys = [{ chord = "alt+r", action = "reconcile" }]
[[windowRules.rules]]
name = "first"

[[windowRules.rules]]
name = "second"
"#,
            "config.toml",
        )
        .unwrap();

        let ValueKind::Object(entries) = value.kind else {
            panic!("expected a root object");
        };
        assert_eq!(entries[1].key, "spacePadding");
        let ValueKind::Object(padding) = &entries[1].value.kind else {
            panic!("expected an inline table");
        };
        assert_eq!(padding[0].key, "top");
        assert_eq!(padding[0].value.kind, ValueKind::Number(4.0));

        let window_rules = &entries[3].value;
        let ValueKind::Object(fields) = &window_rules.kind else {
            panic!("expected the windowRules table");
        };
        let rules = &fields[0].value;
        let ValueKind::Array(rules) = &rules.kind else {
            panic!("expected an array of tables");
        };
        assert_eq!(rules.len(), 2);
        for (index, rule) in rules.iter().enumerate() {
            let ValueKind::Object(fields) = &rule.kind else {
                panic!("expected a rule object");
            };
            let expected = if index == 0 { "first" } else { "second" };
            assert_eq!(fields[0].value.kind, ValueKind::String(expected.to_owned()));
        }
    }

    #[test]
    fn syntax_errors_report_one_based_line_and_column() {
        let error = parse_toml("containerPadding = 1\nloopHz =\n", "config.toml")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("config.toml:2:9:"), "{error}");
    }

    #[test]
    fn values_record_the_span_of_their_first_byte() {
        let value = parse_toml("\n  containerPadding = 12\n", "config.toml").unwrap();
        let ValueKind::Object(entries) = value.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].key_span.unwrap().line, 2);
        assert_eq!(entries[0].key_span.unwrap().column, 3);
        assert_eq!(entries[0].value.span.unwrap().line, 2);
        assert_eq!(entries[0].value.span.unwrap().column, 22);
    }

    #[test]
    fn table_sections_and_dotted_keys_build_the_same_nesting() {
        for source in [
            "[windowRules]\nenabled = false\nadoptExisting = true\n",
            "windowRules.enabled = false\nwindowRules.adoptExisting = true\n",
        ] {
            let value = parse_toml(source, "config.toml").unwrap();
            let ValueKind::Object(entries) = value.kind else {
                panic!("expected an object");
            };
            assert_eq!(entries[0].key, "windowRules");
            let ValueKind::Object(fields) = &entries[0].value.kind else {
                panic!("expected the windowRules table");
            };
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[0].value.kind, ValueKind::Bool(false));
        }

        let section = parse_toml(
            "containerPadding = 9\n[backdrop]\nenabled = false\n[backdrop.focus]\nborder = \"accent\"\n",
            "config.toml",
        )
        .unwrap();
        let ValueKind::Object(entries) = section.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries.len(), 2);
        let ValueKind::Object(backdrop) = &entries[1].value.kind else {
            panic!("expected backdrop");
        };
        let ValueKind::Object(focus) = &backdrop[1].value.kind else {
            panic!("expected backdrop.focus");
        };
        assert_eq!(focus[0].key, "border");
    }

    #[test]
    fn datetime_and_non_finite_floats_are_rejected_with_a_position() {
        let datetime = parse_toml("windowCornerRadius = 1979-05-27T07:32:00Z\n", "config.toml")
            .unwrap_err()
            .to_string();
        assert!(datetime.starts_with("config.toml:1:22:"), "{datetime}");
        assert!(datetime.contains("date and time"), "{datetime}");

        for source in ["floatingMoveStep = inf\n", "floatingMoveStep = nan\n"] {
            let error = parse_toml(source, "config.toml").unwrap_err().to_string();
            assert!(error.starts_with("config.toml:1:"), "{source}: {error}");
            assert!(error.contains("finite"), "{source}: {error}");
        }
    }
}
