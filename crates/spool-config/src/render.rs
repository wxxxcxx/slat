//! Render the canonical document back into a structured format.
//!
//! Used by `spool config show --format` so the bundled default can seed a
//! TOML or YAML file without a second hard-coded default. Rendering is the
//! inverse of the front-ends: the output parses back to the same tree.
//! `EmptyTable` is ambiguous between `{}` and `[]`, so it is refused rather
//! than silently picking one; the bundled default contains no empty tables.

use crate::ConfigError;
use crate::parse::ConfigFormat;
use crate::value::{ConfigValue, ObjectEntry, ValueKind};

pub(crate) fn render(value: &ConfigValue, format: ConfigFormat) -> Result<String, ConfigError> {
    match format {
        ConfigFormat::Json => json_document(value),
        ConfigFormat::Toml => toml_document(value),
        ConfigFormat::Yaml => yaml_document(value),
        ConfigFormat::Lua => Err(ConfigError::new(
            "the Lua front-end renders the bundled source itself",
        )),
    }
}

fn root_entries(value: &ConfigValue) -> Result<&[ObjectEntry], ConfigError> {
    match &value.kind {
        ValueKind::Object(entries) => Ok(entries),
        ValueKind::EmptyTable => Ok(&[]),
        _ => Err(ConfigError::new(
            "the canonical document root is not an object",
        )),
    }
}

fn number(value: f64) -> Result<String, ConfigError> {
    if !value.is_finite() {
        return Err(ConfigError::new(
            "cannot render a non-finite number; the config schema only allows finite numbers",
        ));
    }
    // The canonical document has one number type, so an integral value is
    // rendered without a fraction; re-parsing it yields the same Number.
    if value.fract() == 0.0
        && value.abs() <= 9_007_199_254_740_992.0
        && !(value == 0.0 && value.is_sign_negative())
    {
        return Ok(format!("{}", value as i64));
    }
    Ok(format!("{value:?}"))
}

/// Render object fields in a stable order. Rust's Lua tables iterate in hash
/// order, which would otherwise make `config show` output vary run to run.
fn sorted(entries: &[ObjectEntry]) -> Vec<&ObjectEntry> {
    let mut entries: Vec<&ObjectEntry> = entries.iter().collect();
    entries.sort_by(|left, right| left.key.cmp(&right.key));
    entries
}

fn empty_table_error() -> ConfigError {
    ConfigError::new(
        "cannot render an empty Lua table; it is ambiguous between an empty array and an empty object",
    )
}

// === JSON ===

fn json_document(value: &ConfigValue) -> Result<String, ConfigError> {
    let mut output = String::new();
    json_value(value, 0, &mut output)?;
    output.push('\n');
    Ok(output)
}

fn json_value(value: &ConfigValue, indent: usize, output: &mut String) -> Result<(), ConfigError> {
    match &value.kind {
        ValueKind::Null => output.push_str("null"),
        ValueKind::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        ValueKind::Number(value) => output.push_str(&number(*value)?),
        ValueKind::String(value) => output.push_str(&quoted(value)),
        ValueKind::Array(values) => {
            if values.is_empty() {
                output.push_str("[]");
            } else {
                output.push_str("[\n");
                for (index, value) in values.iter().enumerate() {
                    output.push_str(&" ".repeat(indent + 2));
                    json_value(value, indent + 2, output)?;
                    if index + 1 < values.len() {
                        output.push(',');
                    }
                    output.push('\n');
                }
                output.push_str(&" ".repeat(indent));
                output.push(']');
            }
        }
        ValueKind::Object(entries) => {
            if entries.is_empty() {
                output.push_str("{}");
            } else {
                let entries = sorted(entries);
                output.push_str("{\n");
                for (index, entry) in entries.iter().enumerate() {
                    output.push_str(&" ".repeat(indent + 2));
                    output.push_str(&quoted(&entry.key));
                    output.push_str(": ");
                    json_value(&entry.value, indent + 2, output)?;
                    if index + 1 < entries.len() {
                        output.push(',');
                    }
                    output.push('\n');
                }
                output.push_str(&" ".repeat(indent));
                output.push('}');
            }
        }
        ValueKind::EmptyTable => return Err(empty_table_error()),
    }
    Ok(())
}

// === TOML ===

fn toml_document(value: &ConfigValue) -> Result<String, ConfigError> {
    let entries = sorted(root_entries(value)?);
    let mut output = String::new();
    for entry in entries {
        output.push_str(&toml_key(&entry.key));
        output.push_str(" = ");
        toml_value(&entry.value, 0, false, &mut output)?;
        output.push('\n');
    }
    Ok(output)
}

/// `compact` keeps a value on one line, which inline tables require.
fn toml_value(
    value: &ConfigValue,
    indent: usize,
    compact: bool,
    output: &mut String,
) -> Result<(), ConfigError> {
    match &value.kind {
        ValueKind::Null => {
            return Err(ConfigError::new(
                "TOML cannot represent null; omit the field instead",
            ));
        }
        ValueKind::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        ValueKind::Number(value) => output.push_str(&number(*value)?),
        ValueKind::String(value) => output.push_str(&quoted(value)),
        ValueKind::Array(values) => {
            if values.is_empty() {
                output.push_str("[]");
            } else if compact {
                output.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        output.push_str(", ");
                    }
                    toml_value(value, indent, true, output)?;
                }
                output.push(']');
            } else {
                output.push_str("[\n");
                for value in values {
                    output.push_str(&" ".repeat(indent + 2));
                    toml_value(value, indent + 2, true, output)?;
                    output.push_str(",\n");
                }
                output.push_str(&" ".repeat(indent));
                output.push(']');
            }
        }
        ValueKind::Object(entries) => {
            let entries = sorted(entries);
            output.push('{');
            for (index, entry) in entries.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                output.push(' ');
                output.push_str(&toml_key(&entry.key));
                output.push_str(" = ");
                toml_value(&entry.value, indent, true, output)?;
            }
            if !entries.is_empty() {
                output.push(' ');
            }
            output.push('}');
        }
        ValueKind::EmptyTable => return Err(empty_table_error()),
    }
    Ok(())
}

fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        key.to_owned()
    } else {
        quoted(key)
    }
}

// === YAML ===

fn yaml_document(value: &ConfigValue) -> Result<String, ConfigError> {
    let entries = root_entries(value)?;
    if entries.is_empty() {
        return Ok("{}\n".to_owned());
    }
    let mut output = String::new();
    yaml_object(entries, 0, &mut output)?;
    Ok(output)
}

fn yaml_object(
    entries: &[ObjectEntry],
    indent: usize,
    output: &mut String,
) -> Result<(), ConfigError> {
    for entry in sorted(entries) {
        output.push_str(&" ".repeat(indent));
        output.push_str(&yaml_scalar_string(&entry.key));
        output.push(':');
        match &entry.value.kind {
            ValueKind::Object(inner) if !inner.is_empty() => {
                output.push('\n');
                yaml_object(inner, indent + 2, output)?;
            }
            ValueKind::Object(_) => output.push_str(" {}\n"),
            _ => {
                output.push(' ');
                yaml_inline(&entry.value, output)?;
                output.push('\n');
            }
        }
    }
    Ok(())
}

fn yaml_inline(value: &ConfigValue, output: &mut String) -> Result<(), ConfigError> {
    match &value.kind {
        ValueKind::Null => output.push_str("null"),
        ValueKind::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        ValueKind::Number(value) => output.push_str(&number(*value)?),
        ValueKind::String(value) => output.push_str(&yaml_scalar_string(value)),
        ValueKind::Array(values) => {
            output.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                yaml_inline(value, output)?;
            }
            output.push(']');
        }
        ValueKind::Object(entries) => {
            let entries = sorted(entries);
            output.push('{');
            for (index, entry) in entries.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                output.push_str(&yaml_scalar_string(&entry.key));
                output.push_str(": ");
                yaml_inline(&entry.value, output)?;
            }
            output.push('}');
        }
        ValueKind::EmptyTable => return Err(empty_table_error()),
    }
    Ok(())
}

fn yaml_scalar_string(value: &str) -> String {
    if yaml_plain_safe(value) {
        value.to_owned()
    } else {
        quoted(value)
    }
}

/// A conservative subset of plain scalars: a string that starts with a letter
/// or `_` and only uses characters that cannot be read as a number, boolean,
/// null, comment, anchor, alias or flow indicator.
fn yaml_plain_safe(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !value.chars().all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | '/' | '+' | '$')
    }) {
        return false;
    }
    !matches!(
        value,
        "true" | "false" | "null" | "True" | "False" | "Null" | "TRUE" | "FALSE" | "NULL"
    )
}

// === shared ===

/// A double-quoted scalar valid in JSON, TOML basic strings and YAML
/// double-quoted scalars alike.
fn quoted(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000C}' => output.push_str("\\f"),
            character if character.is_control() => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
    output
}

#[cfg(test)]
mod tests {
    use super::{quoted, render, yaml_scalar_string};
    use crate::parse::ConfigFormat;
    use crate::value::{ConfigValue, ObjectEntry};

    #[test]
    fn yaml_quotes_strings_that_would_be_read_as_another_type() {
        for value in ["true", "null", "0x10", "1.5", " - Finder$", "#11223344"] {
            assert_eq!(yaml_scalar_string(value), format!("{value:?}"));
        }
        for value in ["Finder", "bottomRight", "alt+r", "spacePadding"] {
            assert_eq!(yaml_scalar_string(value), value);
        }
    }

    #[test]
    fn quoting_round_trips_escapes_for_all_three_formats() {
        assert_eq!(quoted("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn toml_refuses_null_and_ambiguous_empty_tables() {
        let null = ConfigValue::object(
            vec![ObjectEntry {
                key: "containerPadding".into(),
                key_span: None,
                value: ConfigValue::null(),
            }],
            None,
        );
        assert!(render(&null, ConfigFormat::Toml).is_err());
        assert!(render(&null, ConfigFormat::Json).is_ok());
        assert!(render(&null, ConfigFormat::Yaml).is_ok());

        let empty = ConfigValue::object(
            vec![ObjectEntry {
                key: "keys".into(),
                key_span: None,
                value: ConfigValue::empty_table(),
            }],
            None,
        );
        for format in [ConfigFormat::Json, ConfigFormat::Toml, ConfigFormat::Yaml] {
            assert!(render(&empty, format).is_err(), "{format:?}");
        }
    }

    #[test]
    fn json_marks_the_type_of_every_leaf() {
        let value = ConfigValue::object(
            vec![ObjectEntry {
                key: "ratioStep".into(),
                key_span: None,
                value: ConfigValue::number(0.05, None),
            }],
            None,
        );
        let rendered = render(&value, ConfigFormat::Json).unwrap();
        assert_eq!(rendered, "{\n  \"ratioStep\": 0.05\n}\n");
    }
}
