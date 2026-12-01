use crate::ConfigError;
use crate::parse::{ConfigFormat, load_value};
use crate::render::render;
use std::path::{Path, PathBuf};

const DEFAULT_SOURCE: &str = include_str!("../../resources/default.toml");
/// Candidate files in the single-file discovery order. The first
/// existing candidate wins; later ones are reported and ignored.
pub const CONFIG_FILE_NAMES: [&str; 4] =
    ["config.toml", "config.yaml", "config.yml", "config.json"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigCandidate {
    pub path: PathBuf,
    pub format: ConfigFormat,
}

/// The result of looking at one config directory in priority order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDiscovery {
    /// `config.toml` in the searched directory. Printed by `config path` when no
    /// candidate exists, because that is where `config reset` writes.
    pub primary: PathBuf,
    pub selected: Option<ConfigCandidate>,
    /// Existing candidates with lower priority than the selected one.
    pub shadowed: Vec<ConfigCandidate>,
    /// The removed Lua front-end file, when present. It is never read and
    /// never participates in discovery; it only drives a one-shot diagnostic.
    pub legacy_init_lua: Option<PathBuf>,
}

impl ConfigDiscovery {
    /// The file Spool reads, or the default location when nothing exists.
    pub fn selected_path(&self) -> &Path {
        self.selected
            .as_ref()
            .map_or(self.primary.as_path(), |candidate| candidate.path.as_path())
    }

    /// The selected front-end. Falls back to TOML so a missing config is
    /// described as the default format rather than an unknown one.
    pub fn selected_format(&self) -> ConfigFormat {
        self.selected
            .as_ref()
            .map_or(ConfigFormat::Toml, |candidate| candidate.format)
    }
}

pub fn bundled_default() -> &'static str {
    DEFAULT_SOURCE
}

/// The bundled default rendered as `format`.
///
/// TOML is the bundled source itself; every other format is rendered from the
/// same TOML document, so `config show --format` never introduces a second
/// runtime default.
pub fn bundled_source(format: ConfigFormat) -> Result<String, ConfigError> {
    if format == ConfigFormat::Toml {
        return Ok(bundled_default().to_owned());
    }
    let value = load_value(bundled_default(), ConfigFormat::Toml, "default.toml")?;
    render(&value, format).map_err(|error| ConfigError::new(format!("default.toml: {error}")))
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("CFFIXED_USER_HOME")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/spool")
}

pub fn user_config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Find the single config file that wins in `dir`, plus the candidates it
/// shadows. Discovery never reads or creates a file.
pub fn discover(dir: &Path) -> ConfigDiscovery {
    let primary = dir.join("config.toml");
    let mut selected: Option<ConfigCandidate> = None;
    let mut shadowed = Vec::new();
    for name in CONFIG_FILE_NAMES {
        let path = dir.join(name);
        if !path.exists() {
            continue;
        }
        let Some(format) = ConfigFormat::from_file_name(name) else {
            continue;
        };
        let candidate = ConfigCandidate { path, format };
        if selected.is_none() {
            selected = Some(candidate);
        } else {
            shadowed.push(candidate);
        }
    }
    let legacy_path = dir.join("init.lua");
    ConfigDiscovery {
        primary,
        selected,
        shadowed,
        legacy_init_lua: legacy_path.exists().then_some(legacy_path),
    }
}

pub fn discover_user() -> ConfigDiscovery {
    discover(&config_dir())
}

/// Print one diagnostic for each existing candidate that lost on priority.
///
/// A legacy `init.lua` is reported once as well, whether or not a data
/// candidate exists. The file is only checked for presence: Spool never
/// reads, rewrites or removes it, and one call never repeats the notice.
pub fn report_discovery(discovery: &ConfigDiscovery) {
    if let Some(path) = &discovery.legacy_init_lua {
        eprintln!(
            concat!(
                "spool: config: {} is a legacy Lua config; Lua config support was removed ",
                "and the file was not read or modified. Rewrite it as TOML/JSON/YAML ",
                "(start from `spool config show --format toml`) to keep your settings.",
            ),
            path.display()
        );
    }
    let Some(selected) = &discovery.selected else {
        return;
    };
    for candidate in &discovery.shadowed {
        eprintln!(
            "spool: config: ignoring {} ({}); {} has higher priority and is the one Spool reads.",
            candidate.path.display(),
            candidate.format.as_str(),
            selected.path.display()
        );
    }
}
