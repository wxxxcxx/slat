//! YAML front-end: bytes to the canonical `ConfigValue` tree.
//!
//! Built directly on the `saphyr-parser` event stream so every node keeps its
//! source position. The parser is YAML 1.2; resolution follows the Core schema
//! only (`true`/`false`, `null`, decimal/hex/octal integers and finite floats).
//! `yes`/`no`/`on`/`off` therefore stay strings, and the document says so.
//!
//! Anchors and aliases are expanded. Duplicate keys, merge keys (`<<`),
//! non-string mapping keys and unknown tags are config errors, not silent
//! rewrites, because the canonical document has no way to express them.

use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan, ValueKind};
use saphyr_parser::{Event, Parser, ScalarStyle, Span, SpannedEventReceiver, Tag};
use std::collections::HashMap;

const MAX_NESTING_DEPTH: usize = 64;

pub(crate) fn parse_yaml(source: &str, source_name: &str) -> Result<ConfigValue, ConfigError> {
    // An empty YAML document is `null` per the spec, but an absent config is a
    // normal state for Spool. Treat blank input like an empty TOML file or an
    // empty Lua chunk: an empty document that keeps every built-in default.
    if source.trim().is_empty() {
        return Ok(ConfigValue::object(Vec::new(), None));
    }

    let mut collector = Collector { events: Vec::new() };
    let mut parser = Parser::new_from_str(source);
    parser.load(&mut collector, true).map_err(|error| {
        let marker = error.marker();
        ConfigError::new(format!(
            "{source_name}:{}:{}: {}",
            marker.line(),
            marker.col() + 1,
            error.info()
        ))
    })?;

    Builder {
        events: collector.events,
        index: 0,
        anchors: HashMap::new(),
        source_name,
    }
    .document()
}

struct Collector<'a> {
    events: Vec<(Event<'a>, Span)>,
}

impl<'a> SpannedEventReceiver<'a> for Collector<'a> {
    fn on_event(&mut self, event: Event<'a>, span: Span) {
        self.events.push((event, span));
    }
}

struct Builder<'a> {
    events: Vec<(Event<'a>, Span)>,
    index: usize,
    anchors: HashMap<usize, ConfigValue>,
    source_name: &'a str,
}

impl<'a> Builder<'a> {
    fn document(&mut self) -> Result<ConfigValue, ConfigError> {
        let (event, span) = self.next()?;
        if !matches!(event, Event::StreamStart) {
            return Err(self.error(span, "expected the start of a YAML stream"));
        }
        let (event, span) = self.next()?;
        match event {
            Event::DocumentStart(_) => {}
            // A stream that contains only comments has no document at all.
            Event::StreamEnd => return Ok(ConfigValue::object(Vec::new(), None)),
            _ => return Err(self.error(span, "expected the start of a YAML document")),
        }

        let value = match self.peek() {
            Some((Event::DocumentEnd, _)) | None => ConfigValue::object(Vec::new(), None),
            Some(_) => self.node(0)?,
        };

        let (event, span) = self.next()?;
        if !matches!(event, Event::DocumentEnd) {
            return Err(self.error(
                span,
                "expected one YAML value; the canonical config document has a single object root",
            ));
        }
        match self.peek() {
            Some((Event::StreamEnd, _)) | None => {
                // A document that is only comments or `null` has no config
                // fields, like an empty TOML file or an empty Lua chunk.
                if matches!(value.kind, ValueKind::Null) {
                    return Ok(ConfigValue::object(Vec::new(), None));
                }
                Ok(value)
            }
            Some((_, span)) => Err(self.error(
                *span,
                "only one YAML document is supported; remove the extra document",
            )),
        }
    }

    fn node(&mut self, depth: usize) -> Result<ConfigValue, ConfigError> {
        if depth > MAX_NESTING_DEPTH {
            return Err(self.error(
                self.peek_span(),
                format!("nesting is deeper than {MAX_NESTING_DEPTH} levels"),
            ));
        }
        let (event, span) = self.next()?;
        match event {
            Event::Scalar(value, style, anchor, tag) => {
                let value = self.scalar(&value, style, tag.as_deref(), span)?;
                self.remember(anchor, &value);
                Ok(value)
            }
            Event::SequenceStart(anchor, tag) => {
                self.check_collection_tag(tag.as_deref(), "sequence", span)?;
                let mut values = Vec::new();
                loop {
                    match self.peek() {
                        Some((Event::SequenceEnd, _)) => {
                            self.next()?;
                            break;
                        }
                        Some(_) => values.push(self.node(depth + 1)?),
                        None => {
                            return Err(
                                self.error(span, "unexpected end of the YAML stream in a sequence")
                            );
                        }
                    }
                }
                let value = ConfigValue::array(values, Some(self.start(span)));
                self.remember(anchor, &value);
                Ok(value)
            }
            Event::MappingStart(anchor, tag) => {
                self.check_collection_tag(tag.as_deref(), "mapping", span)?;
                let value = ConfigValue::object(self.mapping(depth, span)?, Some(self.start(span)));
                self.remember(anchor, &value);
                Ok(value)
            }
            Event::Alias(anchor) => self.anchors.get(&anchor).cloned().ok_or_else(|| {
                self.error(
                    span,
                    "unknown or forward YAML alias; anchors must be defined before use",
                )
            }),
            other => Err(self.error(
                span,
                format!("expected a YAML value, found {}", event_name(&other)),
            )),
        }
    }

    fn mapping(&mut self, depth: usize, span: Span) -> Result<Vec<ObjectEntry>, ConfigError> {
        let mut entries: Vec<ObjectEntry> = Vec::new();
        loop {
            match self.peek() {
                Some((Event::MappingEnd, _)) => {
                    self.next()?;
                    return Ok(entries);
                }
                Some(_) => {}
                None => {
                    return Err(self.error(span, "unexpected end of the YAML stream in a mapping"));
                }
            }

            let (event, key_span) = self.next()?;
            let key = match event {
                Event::Scalar(value, style, _anchor, tag) => {
                    self.scalar(&value, style, tag.as_deref(), key_span)?
                }
                _ => {
                    return Err(
                        self.error(key_span, "mapping keys must be strings, not collections")
                    );
                }
            };
            let ValueKind::String(key) = key.kind else {
                return Err(self.error(
                    key_span,
                    format!(
                        "mapping keys must be strings, found {}; quote the key to keep it a string",
                        key.type_name()
                    ),
                ));
            };
            if key == "<<" {
                return Err(self.error(
                    key_span,
                    "YAML merge keys (<<) are not supported; repeat the fields or use an alias for the value",
                ));
            }
            if entries.iter().any(|entry| entry.key == key) {
                return Err(self.error(key_span, format!("duplicate object field \"{key}\"")));
            }

            let value = self.node(depth + 1)?;
            entries.push(ObjectEntry {
                key,
                key_span: Some(self.start(key_span)),
                value,
            });
        }
    }

    fn scalar(
        &self,
        value: &str,
        style: ScalarStyle,
        tag: Option<&Tag>,
        span: Span,
    ) -> Result<ConfigValue, ConfigError> {
        let source_span = Some(self.start(span));
        if let Some(tag) = tag {
            return self.tagged_scalar(value, tag, span);
        }
        if style != ScalarStyle::Plain {
            return Ok(ConfigValue::string(value.to_owned(), source_span));
        }
        match resolve_plain(value) {
            Plain::Null => Ok(ConfigValue::new(ValueKind::Null, source_span)),
            Plain::Bool(value) => Ok(ConfigValue::bool(value, source_span)),
            Plain::Number(value) => {
                if !value.is_finite() {
                    return Err(self.error(
                        span,
                        "numbers must be finite; YAML .inf and .nan are not supported by the config schema",
                    ));
                }
                Ok(ConfigValue::number(value, source_span))
            }
            Plain::String(value) => Ok(ConfigValue::string(value, source_span)),
        }
    }

    fn tagged_scalar(
        &self,
        value: &str,
        tag: &Tag,
        span: Span,
    ) -> Result<ConfigValue, ConfigError> {
        let source_span = Some(self.start(span));
        if !tag.is_yaml_core_schema() {
            return Err(self.unknown_tag(tag, span));
        }
        match tag.suffix.as_str() {
            "str" => Ok(ConfigValue::string(value.to_owned(), source_span)),
            "null" => Ok(ConfigValue::new(ValueKind::Null, source_span)),
            "bool" => parse_bool(value)
                .map(|value| ConfigValue::bool(value, source_span))
                .ok_or_else(|| self.error(span, format!("`{value}` is not a !!bool value"))),
            "int" => parse_int(value)
                .map(|value| ConfigValue::number(value, source_span))
                .ok_or_else(|| self.error(span, format!("`{value}` is not a !!int value"))),
            "float" => parse_float(value)
                .or_else(|| parse_int(value))
                .filter(|value| value.is_finite())
                .map(|value| ConfigValue::number(value, source_span))
                .ok_or_else(|| {
                    self.error(span, format!("`{value}` is not a finite !!float value"))
                }),
            _ => Err(self.error(span, format!("YAML tag `{tag}` is not valid for a scalar"))),
        }
    }

    fn check_collection_tag(
        &self,
        tag: Option<&Tag>,
        kind: &str,
        span: Span,
    ) -> Result<(), ConfigError> {
        let Some(tag) = tag else {
            return Ok(());
        };
        if !tag.is_yaml_core_schema() {
            return Err(self.unknown_tag(tag, span));
        }
        let expected = if kind == "mapping" { "map" } else { "seq" };
        if tag.suffix != expected {
            return Err(self.error(span, format!("YAML tag `{tag}` is not valid for a {kind}")));
        }
        Ok(())
    }

    fn unknown_tag(&self, tag: &Tag, span: Span) -> ConfigError {
        self.error(
            span,
            format!("unknown YAML tag `{tag}`; only the YAML core tags are supported"),
        )
    }

    fn remember(&mut self, anchor: usize, value: &ConfigValue) {
        if anchor != 0 {
            self.anchors.insert(anchor, value.clone());
        }
    }

    fn peek(&self) -> Option<&(Event<'a>, Span)> {
        self.events.get(self.index)
    }

    fn peek_span(&self) -> Span {
        self.peek().map_or(Span::default(), |(_, span)| *span)
    }

    fn next(&mut self) -> Result<(Event<'a>, Span), ConfigError> {
        let Some(event) = self.events.get(self.index).cloned() else {
            return Err(ConfigError::new(format!(
                "{}: unexpected end of the YAML event stream",
                self.source_name
            )));
        };
        self.index += 1;
        Ok(event)
    }

    fn start(&self, span: Span) -> SourceSpan {
        SourceSpan {
            line: span.start.line(),
            column: span.start.col() + 1,
        }
    }

    fn error(&self, span: Span, message: impl AsRef<str>) -> ConfigError {
        ConfigError::new(format!(
            "{}:{}:{}: {}",
            self.source_name,
            span.start.line(),
            span.start.col() + 1,
            message.as_ref()
        ))
    }
}

enum Plain {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
}

fn resolve_plain(value: &str) -> Plain {
    match value {
        "" | "~" | "null" | "Null" | "NULL" => Plain::Null,
        "true" | "True" | "TRUE" => Plain::Bool(true),
        "false" | "False" | "FALSE" => Plain::Bool(false),
        _ => {
            if let Some(number) = parse_int(value) {
                Plain::Number(number)
            } else if let Some(number) = parse_float(value) {
                Plain::Number(number)
            } else {
                Plain::String(value.to_owned())
            }
        }
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

fn split_sign(value: &str) -> (f64, &str) {
    if let Some(rest) = value.strip_prefix('-') {
        (-1.0, rest)
    } else if let Some(rest) = value.strip_prefix('+') {
        (1.0, rest)
    } else {
        (1.0, value)
    }
}

fn parse_int(value: &str) -> Option<f64> {
    let (sign, rest) = split_sign(value);
    let (radix, digits) = if let Some(digits) = rest.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = rest.strip_prefix("0o") {
        (8, digits)
    } else if !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()) {
        (10, rest)
    } else {
        return None;
    };
    if digits.is_empty() {
        return None;
    }
    let parsed = if radix == 10 {
        rest.parse::<f64>().ok()?
    } else {
        i64::from_str_radix(digits, radix).ok()? as f64
    };
    Some(sign * parsed)
}

fn parse_float(value: &str) -> Option<f64> {
    match value {
        ".inf" | "+.inf" | ".Inf" | "+.Inf" | ".INF" | "+.INF" => return Some(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => return Some(f64::NEG_INFINITY),
        ".nan" | ".NaN" | ".NAN" => return Some(f64::NAN),
        _ => {}
    }
    // A YAML float needs a decimal point or an exponent; a bare integer was
    // already handled by `parse_int` and must not silently become a float.
    if !value.contains('.') && !value.contains('e') && !value.contains('E') {
        return None;
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return None;
    }
    value.parse::<f64>().ok()
}

fn event_name(event: &Event<'_>) -> &'static str {
    match event {
        Event::Nothing => "nothing",
        Event::StreamStart => "the start of the stream",
        Event::StreamEnd => "the end of the stream",
        Event::DocumentStart(_) => "a document start",
        Event::DocumentEnd => "a document end",
        Event::Alias(_) => "an alias",
        Event::Scalar(..) => "a scalar",
        Event::SequenceStart(..) => "a sequence start",
        Event::SequenceEnd => "a sequence end",
        Event::MappingStart(..) => "a mapping start",
        Event::MappingEnd => "a mapping end",
    }
}

#[cfg(test)]
mod tests {
    use super::parse_yaml;
    use crate::value::ValueKind;

    #[test]
    fn parses_block_and_flow_collections_with_core_schema_scalars() {
        let value = parse_yaml(
            r#"
containerPadding: 12.5
spacePadding: { top: 4, bottom: 6 }
standinControls:
  enabled: true
  blur: FALSE
keys:
  - { chord: alt+r, action: reconcile }
"#,
            "config.yaml",
        )
        .unwrap();

        let ValueKind::Object(entries) = value.kind else {
            panic!("expected a root object");
        };
        assert_eq!(entries[0].key, "containerPadding");
        assert_eq!(entries[0].value.kind, ValueKind::Number(12.5));
        let ValueKind::Object(controls) = &entries[2].value.kind else {
            panic!("expected a mapping");
        };
        assert_eq!(controls[0].value.kind, ValueKind::Bool(true));
        assert_eq!(controls[1].value.kind, ValueKind::Bool(false));
        let ValueKind::Array(keys) = &entries[3].value.kind else {
            panic!("expected a sequence");
        };
        assert_eq!(keys.len(), 1);
    }

    #[test]
    fn quoted_scalars_stay_strings_and_plain_yes_no_stay_strings() {
        let value = parse_yaml(
            "ratioStep: \"0.05\"\nfocusWrapping: 'off'\nloopHz: 0x1E\n",
            "config.yaml",
        )
        .unwrap();
        let ValueKind::Object(entries) = value.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].value.kind, ValueKind::String("0.05".into()));
        assert_eq!(entries[1].value.kind, ValueKind::String("off".into()));
        assert_eq!(entries[2].value.kind, ValueKind::Number(30.0));

        let no = parse_yaml("focusWrapping: no\n", "config.yaml").unwrap();
        let ValueKind::Object(entries) = no.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].value.kind, ValueKind::String("no".into()));
    }

    #[test]
    fn anchors_and_aliases_expand_to_plain_data() {
        let value = parse_yaml(
            "spacePadding: &padding { top: 4 }\nminContainerSize: *padding\n",
            "config.yaml",
        )
        .unwrap();
        let ValueKind::Object(entries) = value.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].value, entries[1].value);
    }

    #[test]
    fn syntax_errors_report_one_based_line_and_column() {
        let error = parse_yaml("containerPadding: 1\nkeys: [\n", "config.yaml")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("config.yaml:"), "{error}");
        assert!(error.contains(":3:") || error.contains(":2:"), "{error}");
    }

    #[test]
    fn duplicate_non_string_and_merge_keys_are_rejected() {
        for (source, message) in [
            (
                "containerPadding: 1\ncontainerPadding: 2\n",
                "duplicate object field",
            ),
            ("2: value\n", "mapping keys must be strings"),
            ("true: value\n", "mapping keys must be strings"),
            ("\"<<\": 1\n", "merge keys"),
        ] {
            let error = parse_yaml(source, "config.yaml").unwrap_err().to_string();
            assert!(error.contains(message), "{source}: {error}");
        }
    }

    #[test]
    fn unknown_or_mismatched_tags_are_rejected() {
        for (source, message) in [
            ("containerPadding: !custom 1\n", "unknown YAML tag"),
            ("containerPadding: !!map 1\n", "not valid for a scalar"),
            ("containerPadding: !!binary x\n", "not valid for a scalar"),
        ] {
            let error = parse_yaml(source, "config.yaml").unwrap_err().to_string();
            assert!(error.contains(message), "{source}: {error}");
        }

        let empty_string = parse_yaml("containerPadding: !!str\n", "config.yaml").unwrap();
        let ValueKind::Object(entries) = empty_string.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].value.kind, ValueKind::String(String::new()));
    }

    #[test]
    fn non_finite_numbers_are_rejected_with_a_position() {
        for source in [".inf", "-.inf", ".nan"] {
            let source = format!("floatingMoveStep: {source}\n");
            let error = parse_yaml(&source, "config.yaml").unwrap_err().to_string();
            assert!(error.contains("finite"), "{source}: {error}");
        }
    }

    #[test]
    fn only_one_document_is_supported() {
        let error = parse_yaml(
            "containerPadding: 1\n---\ncontainerPadding: 2\n",
            "config.yaml",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("only one YAML document"), "{error}");
    }

    #[test]
    fn comment_only_and_null_documents_are_empty_documents() {
        for source in ["# nothing here\n", "null\n", "~\n"] {
            let value = parse_yaml(source, "config.yaml").unwrap();
            let ValueKind::Object(entries) = value.kind else {
                panic!("{source}: expected an empty object");
            };
            assert!(entries.is_empty(), "{source}");
        }
    }
}
