use super::facts::{FactValue, RuleFacts};
use std::fmt;

/// Longest accepted `titleRegex` pattern.
pub const MAX_TITLE_REGEX_LEN: usize = 1024;

/// A compiled `titleRegex`. Compilation happens at config load, so a bad
/// pattern rejects the whole document instead of failing per window.
#[derive(Debug, Clone)]
pub struct TitlePattern {
    pattern: String,
    compiled: regex::Regex,
}

impl TitlePattern {
    pub fn new(pattern: &str) -> Result<Self, TitlePatternError> {
        if pattern.len() > MAX_TITLE_REGEX_LEN {
            return Err(TitlePatternError {
                pattern: pattern.to_owned(),
                reason: format!(
                    "is {} bytes long; the limit is {MAX_TITLE_REGEX_LEN} bytes",
                    pattern.len()
                ),
            });
        }
        let compiled = regex::Regex::new(pattern).map_err(|error| TitlePatternError {
            pattern: pattern.to_owned(),
            reason: error.to_string(),
        })?;
        Ok(Self {
            pattern: pattern.to_owned(),
            compiled,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    pub fn is_match(&self, title: &str) -> bool {
        self.compiled.is_match(title)
    }
}

impl PartialEq for TitlePattern {
    fn eq(&self, other: &Self) -> bool {
        self.pattern == other.pattern
    }
}

impl Eq for TitlePattern {}

/// Why one `titleRegex` was rejected. Positions are added by the config
/// validator, which knows the field path and source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitlePatternError {
    pub pattern: String,
    pub reason: String,
}

impl fmt::Display for TitlePatternError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid titleRegex {:?}: {}",
            self.pattern, self.reason
        )
    }
}

impl std::error::Error for TitlePatternError {}

/// The v1 match predicate. Every present field must hold (AND); a missing field
/// does not constrain the window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleMatch {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub title_regex: Option<TitlePattern>,
    pub subrole: Option<String>,
    pub first_window_of_app: Option<bool>,
    pub fullscreen: Option<bool>,
    pub minimized: Option<bool>,
}

impl RuleMatch {
    pub fn is_empty(&self) -> bool {
        self.bundle_id.is_none()
            && self.app_name.is_none()
            && self.title.is_none()
            && self.title_regex.is_none()
            && self.subrole.is_none()
            && self.first_window_of_app.is_none()
            && self.fullscreen.is_none()
            && self.minimized.is_none()
    }

    /// One rule's verdict against the facts.
    ///
    /// A definitively failed key rules the rule out even when another key is
    /// unreadable; otherwise any unreadable key leaves the rule unresolved.
    pub(super) fn evaluate(&self, facts: &RuleFacts) -> RuleMatchOutcome {
        let mut unreadable = false;
        let mut mismatched = false;

        fn compare<T: PartialEq>(
            actual: &FactValue<T>,
            expected: &T,
            unreadable: &mut bool,
            mismatched: &mut bool,
        ) {
            match actual {
                FactValue::Unknown => *unreadable = true,
                FactValue::Known(value) => {
                    if value != expected {
                        *mismatched = true;
                    }
                }
            }
        }

        if let Some(expected) = &self.bundle_id {
            compare(
                &facts.bundle_id,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = &self.app_name {
            compare(
                &facts.app_name,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = &self.title {
            compare(
                &facts.title,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(pattern) = &self.title_regex {
            match &facts.title {
                FactValue::Unknown => unreadable = true,
                FactValue::Known(title) => {
                    if !title
                        .as_deref()
                        .is_some_and(|title| pattern.is_match(title))
                    {
                        mismatched = true;
                    }
                }
            }
        }
        if let Some(expected) = &self.subrole {
            compare(
                &facts.subrole,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.first_window_of_app {
            compare(
                &facts.first_window_of_app,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.fullscreen {
            compare(
                &facts.fullscreen,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.minimized {
            compare(
                &facts.minimized,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }

        if mismatched {
            RuleMatchOutcome::NotMatched
        } else if unreadable {
            RuleMatchOutcome::Unresolved
        } else {
            RuleMatchOutcome::Matched
        }
    }

    /// A canonical, debug-friendly rendering used by `spool rules list`.
    pub fn summary(&self) -> String {
        let mut fields = Vec::new();
        if let Some(value) = &self.bundle_id {
            fields.push(format!("bundleId={value:?}"));
        }
        if let Some(value) = &self.app_name {
            fields.push(format!("appName={value:?}"));
        }
        if let Some(value) = &self.title {
            fields.push(format!("title={value:?}"));
        }
        if let Some(value) = &self.title_regex {
            fields.push(format!("titleRegex={:?}", value.as_str()));
        }
        if let Some(value) = &self.subrole {
            fields.push(format!("subrole={value:?}"));
        }
        if let Some(value) = self.first_window_of_app {
            fields.push(format!("firstWindowOfApp={value}"));
        }
        if let Some(value) = self.fullscreen {
            fields.push(format!("fullscreen={value}"));
        }
        if let Some(value) = self.minimized {
            fields.push(format!("minimized={value}"));
        }
        fields.join(", ")
    }
}

pub(super) enum RuleMatchOutcome {
    Matched,
    NotMatched,
    Unresolved,
}
