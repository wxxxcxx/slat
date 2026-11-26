//! Canonical configuration loading for Spool.
//!
//! JSON, TOML, YAML and Lua are front-ends: all produce the same pure-data
//! document and the same validator turns it into `LayoutConfig` plus
//! `RuleSet`.

#![forbid(unsafe_code)]

mod error;
mod files;
mod json;
mod lua;
mod migrate;
mod parse;
mod render;
mod toml;
mod validate;
mod value;
mod yaml;

pub use error::{ConfigError, ConfigFileError};
pub use files::{
    ConfigCandidate, ConfigDiscovery, ResetReport, bundled_default, bundled_source, check,
    check_document, config_dir, discover, discover_user, load_startup, load_startup_document,
    report_discovery, reset, user_config_path,
};
pub use migrate::{MigrationReport, migrate};
pub use parse::{
    ConfigDocument, ConfigFormat, load_document, load_from_source, parse_bindings, parse_source,
};
