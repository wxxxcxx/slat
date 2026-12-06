#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// Config load diagnostics are intentionally printed to stderr: the loader must
// surface legacy/shadowed files and parse failures before falling back to
// defaults, and the daemon owns stdout. Structured diagnostics plumbing is a
// separate refactor ticket; stdout stays denied in this crate.
#![allow(clippy::print_stderr)]
//! Canonical configuration loading for Spool.
//!
//! JSON, TOML and YAML are front-ends: all produce the same pure-data
//! document and the same validator turns it into `LayoutConfig` plus
//! `RuleSet`.

#![forbid(unsafe_code)]

mod error;
mod files;
mod json;
mod parse;
mod render;
mod toml;
mod validate;
mod value;
mod yaml;

pub use error::{ConfigError, ConfigFileError, ConfigWarning};
pub use files::{
    ConfigCandidate, ConfigDiscovery, ResetReport, bundled_default, bundled_source, check,
    check_document, config_dir, discover, discover_user, load_startup, load_startup_document,
    report_discovery, report_warnings, reset, user_config_path,
};
pub use parse::{
    ConfigDocument, ConfigFormat, load_document, load_from_source, parse_bindings, parse_source,
};
