//! JSON front-end: bytes to the canonical `ConfigValue` tree.
//!
//! The tree keeps a source span per value and per object key so validation
//! errors can be reported as `file:line:col`. Hand-written because JSON
//! parsers in the workspace do not retain token positions.

use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan, ValueKind};

const MAX_NESTING_DEPTH: usize = 64;

pub(crate) fn parse_json(source: &str, source_name: &str) -> Result<ConfigValue, ConfigError> {
    let mut parser = Parser::new(source, source_name);
    parser.skip_whitespace();
    let value = parser.value(0)?;
    parser.skip_whitespace();
    if parser.position != parser.bytes.len() {
        return Err(parser.error_at(parser.position, "unexpected characters after the document"));
    }
    Ok(value)
}

struct Parser<'a> {
    source: &'a str,
    source_name: &'a str,
    bytes: &'a [u8],
    position: usize,
    line_starts: Vec<usize>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str, source_name: &'a str) -> Self {
        let mut line_starts = vec![0];
        for (offset, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(offset + 1);
            }
        }
        Self {
            source,
            source_name,
            bytes: source.as_bytes(),
            position: 0,
            line_starts,
        }
    }

    fn value(&mut self, depth: usize) -> Result<ConfigValue, ConfigError> {
        if depth > MAX_NESTING_DEPTH {
            return Err(self.error_at(
                self.position,
                format!("nesting is deeper than {MAX_NESTING_DEPTH} levels"),
            ));
        }
        let start = self.position;
        let span = Some(self.span(start));
        match self.peek() {
            Some(b'{') => self.object(depth, span),
            Some(b'[') => self.array(depth, span),
            Some(b'"') => self.string().map(|value| ConfigValue::string(value, span)),
            Some(b't') => self.literal("true", ValueKind::Bool(true), span),
            Some(b'f') => self.literal("false", ValueKind::Bool(false), span),
            Some(b'n') => self.literal("null", ValueKind::Null, span),
            Some(b'-' | b'0'..=b'9') => self.number(span),
            None => Err(self.error_at(start, "unexpected end of input; expected a value")),
            Some(byte) => Err(self.error_at(
                start,
                format!("unexpected character '{}'; expected a value", byte as char),
            )),
        }
    }

    fn object(
        &mut self,
        depth: usize,
        span: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        self.position += 1;
        self.skip_whitespace();
        let mut entries: Vec<ObjectEntry> = Vec::new();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Ok(ConfigValue::object(entries, span));
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(self.error_at(self.position, "expected a quoted object field name"));
            }
            let key_start = self.position;
            let key_span = Some(self.span(key_start));
            let key = self.string()?;
            if entries.iter().any(|entry| entry.key == key) {
                return Err(self.error_at(key_start, format!("duplicate object field \"{key}\"")));
            }
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(
                    self.error_at(self.position, "expected ':' after the object field name")
                );
            }
            self.position += 1;
            self.skip_whitespace();
            let value = self.value(depth + 1)?;
            entries.push(ObjectEntry {
                key,
                key_span,
                value,
            });
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b'}') => {
                    self.position += 1;
                    return Ok(ConfigValue::object(entries, span));
                }
                None => {
                    return Err(self.error_at(
                        self.position,
                        "unexpected end of input; expected ',' or '}'",
                    ));
                }
                Some(byte) => {
                    return Err(self.error_at(
                        self.position,
                        format!(
                            "unexpected character '{}'; expected ',' or '}}'",
                            byte as char
                        ),
                    ));
                }
            }
        }
    }

    fn array(
        &mut self,
        depth: usize,
        span: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        self.position += 1;
        self.skip_whitespace();
        let mut values = Vec::new();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Ok(ConfigValue::array(values, span));
        }
        loop {
            self.skip_whitespace();
            values.push(self.value(depth + 1)?);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.position += 1;
                }
                Some(b']') => {
                    self.position += 1;
                    return Ok(ConfigValue::array(values, span));
                }
                None => {
                    return Err(self.error_at(
                        self.position,
                        "unexpected end of input; expected ',' or ']'",
                    ));
                }
                Some(byte) => {
                    return Err(self.error_at(
                        self.position,
                        format!(
                            "unexpected character '{}'; expected ',' or ']'",
                            byte as char
                        ),
                    ));
                }
            }
        }
    }

    fn string(&mut self) -> Result<String, ConfigError> {
        debug_assert_eq!(self.peek(), Some(b'"'));
        self.position += 1;
        let mut value = String::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err(self.error_at(self.position, "unterminated string"));
            };
            match byte {
                b'"' => {
                    self.position += 1;
                    return Ok(value);
                }
                b'\\' => {
                    self.position += 1;
                    self.escape(&mut value)?;
                }
                0x00..=0x1F => {
                    return Err(
                        self.error_at(self.position, "unescaped control character in string")
                    );
                }
                0x80..=0xFF => {
                    // Invariant: `source` is valid UTF-8, so any byte at a char
                    // boundary starts a character.
                    #[allow(clippy::expect_used)]
                    let character = self.source[self.position..]
                        .chars()
                        .next()
                        .expect("a byte in a valid UTF-8 string starts a character");
                    value.push(character);
                    self.position += character.len_utf8();
                }
                _ => {
                    value.push(byte as char);
                    self.position += 1;
                }
            }
        }
    }

    fn escape(&mut self, value: &mut String) -> Result<(), ConfigError> {
        let Some(byte) = self.peek() else {
            return Err(self.error_at(self.position, "unterminated escape sequence"));
        };
        self.position += 1;
        match byte {
            b'"' => value.push('"'),
            b'\\' => value.push('\\'),
            b'/' => value.push('/'),
            b'b' => value.push('\u{0008}'),
            b'f' => value.push('\u{000C}'),
            b'n' => value.push('\n'),
            b'r' => value.push('\r'),
            b't' => value.push('\t'),
            b'u' => {
                let first = self.hex_quad()?;
                let scalar = if (0xD800..=0xDBFF).contains(&first) {
                    if self.peek() != Some(b'\\')
                        || self.bytes.get(self.position + 1) != Some(&b'u')
                    {
                        return Err(self.error_at(
                            self.position,
                            "high surrogate must be followed by a low surrogate",
                        ));
                    }
                    self.position += 2;
                    let second = self.hex_quad()?;
                    if !(0xDC00..=0xDFFF).contains(&second) {
                        return Err(self.error_at(
                            self.position,
                            "high surrogate must be followed by a low surrogate",
                        ));
                    }
                    0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00)
                } else if (0xDC00..=0xDFFF).contains(&first) {
                    return Err(self.error_at(self.position, "lone low surrogate in string"));
                } else {
                    u32::from(first)
                };
                let character = char::from_u32(scalar).ok_or_else(|| {
                    self.error_at(self.position, "unicode escape is not a valid character")
                })?;
                value.push(character);
            }
            other => {
                return Err(self.error_at(
                    self.position - 1,
                    format!("invalid escape sequence '\\{}'", other as char),
                ));
            }
        }
        Ok(())
    }

    fn hex_quad(&mut self) -> Result<u16, ConfigError> {
        let start = self.position;
        let end = start + 4;
        let Some(digits) = self.bytes.get(start..end) else {
            return Err(self.error_at(start, "a unicode escape needs four hex digits"));
        };
        let mut value = 0_u16;
        for &digit in digits {
            let Some(nibble) = (digit as char).to_digit(16) else {
                return Err(self.error_at(start, "a unicode escape needs four hex digits"));
            };
            value = value * 16 + nibble as u16;
        }
        self.position = end;
        Ok(value)
    }

    fn number(&mut self, span: Option<SourceSpan>) -> Result<ConfigValue, ConfigError> {
        let start = self.position;
        if self.peek() == Some(b'-') {
            self.position += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.position += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error_at(start, "invalid number with a leading zero"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.position += 1;
                }
            }
            _ => return Err(self.error_at(start, "invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.position += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error_at(start, "a decimal point needs at least one digit"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error_at(start, "an exponent needs at least one digit"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.position += 1;
            }
        }
        let text = &self.source[start..self.position];
        let value = text
            .parse::<f64>()
            .map_err(|_| self.error_at(start, "invalid number"))?;
        if !value.is_finite() {
            return Err(self.error_at(start, "number is out of range"));
        }
        Ok(ConfigValue::number(value, span))
    }

    fn literal(
        &mut self,
        text: &str,
        kind: ValueKind,
        span: Option<SourceSpan>,
    ) -> Result<ConfigValue, ConfigError> {
        let start = self.position;
        let end = start + text.len();
        if self.source.get(start..end) != Some(text) {
            return Err(self.error_at(start, format!("expected '{text}'")));
        }
        self.position = end;
        Ok(ConfigValue::new(kind, span))
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.position += 1;
        }
    }

    fn span(&self, offset: usize) -> SourceSpan {
        let line_index = self.line_starts.partition_point(|start| *start <= offset) - 1;
        let line_start = self.line_starts[line_index];
        let column = self.source[line_start..offset].chars().count() + 1;
        SourceSpan {
            line: line_index + 1,
            column,
        }
    }

    fn error_at(&self, offset: usize, message: impl AsRef<str>) -> ConfigError {
        let span = self.span(offset.min(self.source.len()));
        ConfigError::new(format!(
            "{}:{}:{}: {}",
            self.source_name,
            span.line,
            span.column,
            message.as_ref()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_json;
    use crate::value::ValueKind;

    #[test]
    fn parses_objects_arrays_escapes_and_numbers() {
        let value = parse_json(
            r#"{"a": [1, -2.5e2, true, false, null], "b": "xé😀"}"#,
            "config.json",
        )
        .unwrap();
        let ValueKind::Object(entries) = value.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].key, "a");
        let ValueKind::Array(values) = &entries[0].value.kind else {
            panic!("expected an array");
        };
        assert_eq!(values.len(), 5);
        assert_eq!(values[0].kind, ValueKind::Number(1.0));
        assert_eq!(values[1].kind, ValueKind::Number(-250.0));
        assert_eq!(values[4].kind, ValueKind::Null);
        assert_eq!(entries[1].value.kind, ValueKind::String("xé😀".into()));
    }

    #[test]
    fn syntax_errors_report_one_based_line_and_column() {
        let error = parse_json("{\n  \"a\": 1,\n}\n", "config.json")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("config.json:3:1:"), "{error}");

        let trailing = parse_json("{} x", "config.json").unwrap_err().to_string();
        assert!(trailing.starts_with("config.json:1:4:"), "{trailing}");
    }

    #[test]
    fn duplicate_and_malformed_fields_are_rejected() {
        for (source, expected) in [
            (r#"{"a": 1, "a": 2}"#, "duplicate object field"),
            (r#"{"a" 1}"#, "expected ':'"),
            (r#"{"a": 01}"#, "leading zero"),
            (r#"{"a": "x"#, "unterminated string"),
            (r#"{"a": [1,]}"#, "expected a value"),
        ] {
            let error = parse_json(source, "config.json").unwrap_err().to_string();
            assert!(error.contains(expected), "{source}: {error}");
        }
    }

    #[test]
    fn values_record_the_span_of_their_first_byte() {
        let value = parse_json("\n  {\"key\": \"v\"}", "config.json").unwrap();
        assert_eq!(value.span.unwrap().line, 2);
        assert_eq!(value.span.unwrap().column, 3);
        let ValueKind::Object(entries) = value.kind else {
            panic!("expected an object");
        };
        assert_eq!(entries[0].key_span.unwrap().column, 4);
        assert_eq!(entries[0].value.span.unwrap().column, 11);
    }
}
