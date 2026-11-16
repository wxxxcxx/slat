//! Lua configuration loading for Spool.

#![forbid(unsafe_code)]

mod error;
mod files;
mod lua;
mod parse;

pub use error::{ConfigError, ConfigFileError};
pub use files::{ResetReport, bundled_default, check, load_startup, reset, user_config_path};
pub use parse::{load_from_source, parse_bindings, parse_source};
