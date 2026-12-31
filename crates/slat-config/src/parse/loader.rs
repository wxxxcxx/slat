use crate::ConfigError;
use crate::json::parse_json;
use crate::toml::parse_toml;
use crate::validate::validate_document;
use crate::value::ConfigValue;
use crate::yaml::parse_yaml;
use slat_platform_api::legacy::{LayoutConfig, RuleSet};
use std::path::Path;

/// A config front-end supported by the canonical document pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Json,
    Toml,
    Yaml,
}

impl ConfigFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Toml => "toml",
            Self::Yaml => "yaml",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::from_name(&extension)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "json" => Some(Self::Json),
            "toml" => Some(Self::Toml),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    pub(crate) fn from_file_name(name: &str) -> Option<Self> {
        Self::from_path(Path::new(name))
    }
}

/// The validated canonical config document.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigDocument {
    pub layout: LayoutConfig,
    pub rule_set: RuleSet,
    /// Unknown keys found while validating: the key is ignored and the rest
    /// of the document stays in effect. Empty for a bundled or default document.
    pub warnings: Vec<crate::ConfigWarning>,
}

impl ConfigDocument {
    pub(crate) fn built_in() -> Self {
        Self {
            layout: LayoutConfig::default(),
            rule_set: RuleSet::default(),
            warnings: Vec::new(),
        }
    }
}

/// Parse one front-end into the canonical tree and run the single validator.
///
/// `source_name` becomes the `file:line:col` position prefix in every error.
pub fn load_document(
    source: &str,
    format: ConfigFormat,
    source_name: &str,
) -> Result<ConfigDocument, ConfigError> {
    let value = load_value(source, format, source_name)?;
    validate_document(&value, source_name)
}

/// Parse one front-end into the canonical tree without validating it.
///
/// `config show --format` uses this to render the bundled TOML default into
/// another format without a second runtime default.
pub(crate) fn load_value(
    source: &str,
    format: ConfigFormat,
    source_name: &str,
) -> Result<ConfigValue, ConfigError> {
    match format {
        ConfigFormat::Json => parse_json(source, source_name),
        ConfigFormat::Toml => parse_toml(source, source_name),
        ConfigFormat::Yaml => parse_yaml(source, source_name),
    }
}

/// Parse a TOML config source into a `LayoutConfig`.
pub fn parse_source(source: &str, source_name: &str) -> Result<LayoutConfig, ConfigError> {
    load_document(source, ConfigFormat::Toml, source_name).map(|document| document.layout)
}

pub fn parse_bindings(
    source: &str,
) -> Result<Vec<slat_platform_api::legacy::KeyBinding>, ConfigError> {
    Ok(parse_source(source, "config.toml")?.key_bindings)
}

pub fn load_from_source(source: &str, bundled_source: Option<&str>) -> LayoutConfig {
    match parse_source(source, "config.toml") {
        Ok(config) => config,
        Err(error) => {
            eprintln!("slat: config error: {error}; using bundled defaults.");
            parse_bundled_or_default(bundled_source)
        }
    }
}

pub(crate) fn parse_bundled_or_default(bundled_source: Option<&str>) -> LayoutConfig {
    bundled_document(bundled_source).layout
}

pub(crate) fn bundled_document(bundled_source: Option<&str>) -> ConfigDocument {
    let Some(bundled_source) = bundled_source else {
        eprintln!(
            "slat: bundled default error: the bundled default configuration is missing; using built-in defaults."
        );
        return ConfigDocument::built_in();
    };
    match load_document(bundled_source, ConfigFormat::Toml, "default.toml") {
        Ok(document) => document,
        Err(error) => {
            eprintln!("slat: bundled default error: {error}; using built-in defaults.");
            ConfigDocument::built_in()
        }
    }
}
