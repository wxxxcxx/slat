//! The canonical config document tree shared by every front-end.
//!
//! Front-ends only produce this tree. The validator in `validate.rs` is the
//! single place that gives it meaning. Spans are present for structured
//! front-ends (JSON) and absent for Lua, whose tables do not carry source
//! positions.

/// A 1-based source position. Only structured front-ends can provide one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceSpan {
    pub(crate) line: usize,
    pub(crate) column: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectEntry {
    pub(crate) key: String,
    pub(crate) key_span: Option<SourceSpan>,
    pub(crate) value: ConfigValue,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ValueKind {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<ConfigValue>),
    Object(Vec<ObjectEntry>),
    /// An empty Lua table. It can mean `{}` or `[]`, so the validator may read
    /// it as either an empty object or an empty array.
    EmptyTable,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigValue {
    pub(crate) kind: ValueKind,
    pub(crate) span: Option<SourceSpan>,
}

impl ConfigValue {
    pub(crate) fn new(kind: ValueKind, span: Option<SourceSpan>) -> Self {
        Self { kind, span }
    }

    pub(crate) fn null() -> Self {
        Self::new(ValueKind::Null, None)
    }

    pub(crate) fn bool(value: bool, span: Option<SourceSpan>) -> Self {
        Self::new(ValueKind::Bool(value), span)
    }

    pub(crate) fn number(value: f64, span: Option<SourceSpan>) -> Self {
        Self::new(ValueKind::Number(value), span)
    }

    pub(crate) fn string(value: String, span: Option<SourceSpan>) -> Self {
        Self::new(ValueKind::String(value), span)
    }

    pub(crate) fn array(values: Vec<ConfigValue>, span: Option<SourceSpan>) -> Self {
        Self::new(ValueKind::Array(values), span)
    }

    pub(crate) fn object(entries: Vec<ObjectEntry>, span: Option<SourceSpan>) -> Self {
        Self::new(ValueKind::Object(entries), span)
    }

    pub(crate) fn empty_table() -> Self {
        Self::new(ValueKind::EmptyTable, None)
    }

    pub(crate) fn type_name(&self) -> &'static str {
        match self.kind {
            ValueKind::Null => "null",
            ValueKind::Bool(_) => "boolean",
            ValueKind::Number(_) => "number",
            ValueKind::String(_) => "string",
            ValueKind::Array(_) => "array",
            ValueKind::Object(_) => "object",
            ValueKind::EmptyTable => "table",
        }
    }
}

/// Top-level config names. Unknown Lua globals are ignored so that helper
/// variables and future fields never make an otherwise valid file fail.
pub(crate) const KNOWN_TOP_LEVEL_FIELDS: [&str; 19] = [
    "schemaVersion",
    "spacePadding",
    "containerPadding",
    "loopHz",
    "floatingMoveStep",
    "offscreenCorner",
    "snapshotRefreshIntervalMs",
    "minContainerSize",
    "windowCornerRadius",
    "backdrop",
    "standinControls",
    "focusWrapping",
    "ratioPresets",
    "ratioStep",
    "windowFrameAnimation",
    "spaceSwitchAnimation",
    "spaceStretchDurationMs",
    "keys",
    "windowRules",
];

pub(crate) fn field_path(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

impl ConfigValue {
    /// A span-free, key-order-insensitive description used by cross-format
    /// parity tests and by `config migrate`'s render round-trip check. Object
    /// field order is not part of the canonical document.
    pub(crate) fn canonical_form(&self) -> String {
        match &self.kind {
            ValueKind::Null => "null".to_owned(),
            ValueKind::Bool(value) => format!("bool:{value}"),
            ValueKind::Number(value) => format!("number:{value:?}"),
            ValueKind::String(value) => format!("string:{value:?}"),
            ValueKind::Array(values) => format!(
                "[{}]",
                values
                    .iter()
                    .map(ConfigValue::canonical_form)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            ValueKind::Object(entries) => {
                let mut fields = entries
                    .iter()
                    .map(|entry| format!("{}:{}", entry.key, entry.value.canonical_form()))
                    .collect::<Vec<_>>();
                fields.sort();
                format!("{{{}}}", fields.join(","))
            }
            ValueKind::EmptyTable => "empty".to_owned(),
        }
    }

    /// First path at which this tree contains an ambiguous empty Lua table.
    /// TOML cannot express whether it means `{}` or `[]`, so callers that
    /// render into a data format must reject rather than guess.
    pub(crate) fn empty_table_path(&self, path: &str) -> Option<String> {
        match &self.kind {
            ValueKind::EmptyTable => Some(path.to_owned()),
            ValueKind::Object(entries) => entries
                .iter()
                .find_map(|entry| entry.value.empty_table_path(&field_path(path, &entry.key))),
            ValueKind::Array(values) => values
                .iter()
                .enumerate()
                .find_map(|(index, value)| value.empty_table_path(&index_path(path, index + 1))),
            _ => None,
        }
    }

    /// Top-level field count of a canonical object document.
    pub(crate) fn top_level_field_count(&self) -> usize {
        match &self.kind {
            ValueKind::Object(entries) => entries.len(),
            _ => 0,
        }
    }
}

pub(crate) fn index_path(path: &str, index: usize) -> String {
    if path.is_empty() {
        format!("[{index}]")
    } else {
        format!("{path}[{index}]")
    }
}
