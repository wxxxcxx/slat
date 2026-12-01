use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan, ValueKind};
use saphyr_parser::{Event, Parser, ScalarStyle, Span, SpannedEventReceiver, Tag};
use std::collections::HashMap;

use super::scalars::{Plain, event_name, parse_bool, parse_float, parse_int, resolve_plain};
const MAX_NESTING_DEPTH: usize = 64;

pub(crate) fn parse_yaml(source: &str, source_name: &str) -> Result<ConfigValue, ConfigError> {
    // An empty YAML document is `null` per the spec, but an absent config is a
    // normal state for Spool. Treat blank input like an empty TOML file or an
    // empty TOML document: an empty document that keeps every built-in default.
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
                // fields, like an empty TOML file.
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
