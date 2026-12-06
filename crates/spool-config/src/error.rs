use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    message: String,
}

impl ConfigError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

/// An unknown config key: reported, never fatal. The key is ignored and the
/// rest of the document stays in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    path: String,
    file: String,
    position: Option<(usize, usize)>,
}

impl ConfigWarning {
    pub(crate) fn new(
        path: impl Into<String>,
        file: impl Into<String>,
        position: Option<(usize, usize)>,
    ) -> Self {
        Self {
            path: path.into(),
            file: file.into(),
            position,
        }
    }

    /// The key path inside the document, e.g. `backdrop.focus.glow`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The source file the key was read from.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The 1-based `(line, column)` of the key, when the front-end knows it.
    pub fn position(&self) -> Option<(usize, usize)> {
        self.position
    }

    /// File order, so several warnings read like the file.
    pub(crate) fn sort_key(&self) -> (usize, usize) {
        self.position.unwrap_or((usize::MAX, usize::MAX))
    }
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.position {
            Some((line, column)) => write!(
                formatter,
                "{}:{line}:{column}: {}: unknown config key",
                self.file, self.path
            ),
            None => write!(
                formatter,
                "{}: {}: unknown config key",
                self.file, self.path
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFileError {
    message: String,
}

impl ConfigFileError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigFileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ConfigFileError {}
