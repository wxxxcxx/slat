use crate::parse::{ConfigDocument, ConfigFormat, bundled_document, load_document, load_value};
use crate::render::render;
use crate::{ConfigError, ConfigFileError};
use spool_domain::LayoutConfig;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const BACKUP_SUFFIX: &str = ".bak";
const DEFAULT_SOURCE: &str = include_str!("../resources/default.toml");
/// Candidate files in the single-file discovery order. The first
/// existing candidate wins; later ones are reported and ignored.
pub const CONFIG_FILE_NAMES: [&str; 4] =
    ["config.toml", "config.yaml", "config.yml", "config.json"];
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetReport {
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
}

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
            "spool: config: {} is a legacy Lua config; Lua config support was removed and the file was not read or modified. Rewrite it as TOML/JSON/YAML (start from `spool config show --format toml`) to keep your settings.",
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

pub fn check(path: &Path) -> Result<LayoutConfig, ConfigFileError> {
    Ok(check_document(path)?.layout)
}

pub fn check_document(path: &Path) -> Result<ConfigDocument, ConfigFileError> {
    if !path.exists() {
        return Err(ConfigFileError::new(format!(
            "no config file at {}",
            path.display()
        )));
    }
    let format = format_for_file(path)?;
    let source = fs::read_to_string(path).map_err(|error| {
        ConfigFileError::new(format!("config error at {}: {error}", path.display()))
    })?;
    load_document(&source, format, &path.display().to_string())
        .map_err(|error| ConfigFileError::new(error.to_string()))
}

pub fn reset(path: &Path) -> Result<ResetReport, ConfigFileError> {
    reset_with_default(path, None, Some(bundled_default()))
}

pub fn load_startup(path: &Path) -> LayoutConfig {
    load_startup_document(path).layout
}

pub fn load_startup_document(path: &Path) -> ConfigDocument {
    // A missing config is a normal state: run on the bundled defaults and never
    // create the file. Only `spool config reset` writes it, because that is the
    // user explicitly asking for it.
    if !path.exists() {
        eprintln!(
            "spool: no config file at {}; using built-in defaults (the file is not created automatically).",
            path.display()
        );
        return bundled_document(Some(bundled_default()));
    }
    let format = match ConfigFormat::from_path(path) {
        Some(format) => format,
        None => {
            report_file_failure(path, "unsupported config file name");
            return bundled_document(Some(bundled_default()));
        }
    };
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            report_file_failure(path, &error.to_string());
            return bundled_document(Some(bundled_default()));
        }
    };
    match load_document(&source, format, &path.display().to_string()) {
        Ok(document) => document,
        Err(error) => {
            eprintln!("spool: config error: {error}; using bundled defaults.");
            bundled_document(Some(bundled_default()))
        }
    }
}

fn format_for_file(path: &Path) -> Result<ConfigFormat, ConfigFileError> {
    ConfigFormat::from_path(path).ok_or_else(|| {
        ConfigFileError::new(format!(
            "unsupported config file {}; expected a .json, .toml, .yaml or .yml file",
            path.display()
        ))
    })
}

fn reset_with_default(
    path: &Path,
    backup_path: Option<&Path>,
    default_source: Option<&str>,
) -> Result<ResetReport, ConfigFileError> {
    let default_source = default_source
        .ok_or_else(|| ConfigFileError::new("the bundled default configuration is missing"))?;

    let backup_path = if path.exists() {
        let backup = backup_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.display())));
        let existing = fs::read(path).map_err(|error| {
            ConfigFileError::new(format!(
                "cannot back up {} to {}: {error}",
                path.display(),
                backup.display()
            ))
        })?;
        atomic_write(&backup, &existing).map_err(|error| {
            ConfigFileError::new(format!(
                "cannot back up {} to {}: {error}",
                path.display(),
                backup.display()
            ))
        })?;
        Some(backup)
    } else {
        None
    };

    atomic_write(path, default_source.as_bytes()).map_err(|error| {
        ConfigFileError::new(format!(
            "cannot write the default configuration to {}: {error}",
            path.display()
        ))
    })?;
    Ok(ResetReport {
        path: path.to_path_buf(),
        backup_path,
    })
}

fn report_file_failure(path: &Path, reason: &str) {
    eprintln!(
        "spool: config error at {}: {reason}; using bundled defaults.",
        path.display()
    );
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.toml");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{file_name}.spool-tmp-{}-{nonce}-{counter}",
        std::process::id()
    ));

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{bundled_source, check, discover, load_startup, reset, reset_with_default};
    use crate::{ConfigFormat, bundled_default};
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "spool-config-{name}-{}-{}",
            std::process::id(),
            SystemTimeNow::nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    struct SystemTimeNow;
    impl SystemTimeNow {
        fn nanos() -> u128 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        }
    }

    #[test]
    fn check_is_read_only_and_distinguishes_missing_and_invalid_files() {
        let directory = temp_dir("check");
        let path = directory.join("config.toml");
        let missing = check(&path).unwrap_err().to_string();
        assert_eq!(missing, format!("no config file at {}", path.display()));
        assert!(!path.exists());

        fs::write(&path, "containerPadding = 21\n").unwrap();
        assert_eq!(check(&path).unwrap().container_padding, 21.0);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 21\n"
        );

        fs::write(&path, "containerPadding = \"wide\"\n").unwrap();
        let error = check(&path).unwrap_err().to_string();
        assert!(error.contains("containerPadding"), "{error}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = \"wide\"\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn check_document_reads_the_window_rules_kill_switch_from_the_selected_file() {
        let directory = temp_dir("check-rules");
        let path = directory.join("config.toml");
        fs::write(
            &path,
            "[windowRules]\nenabled = false\nrules = [{ name = 'x', match = { appName = 'X' }, action = { floating = true } }]\n",
        )
        .unwrap();

        // A fresh load is what a daemon restart does: the switch is still off.
        let document = super::check_document(&path).unwrap();
        assert!(!document.rule_set.enabled);
        assert_eq!(document.rule_set.rules.len(), 1);

        fs::write(&path, "[windowRules]\nenabled = true\n").unwrap();
        let document = super::check_document(&path).unwrap();
        assert!(document.rule_set.enabled);
        assert!(document.rule_set.rules.is_empty());

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn check_reads_json_and_keeps_the_file_byte_identical() {
        let directory = temp_dir("check-json");
        let path = directory.join("config.json");
        let source = "{\n  \"containerPadding\": 21,\n  \"windowRules\": {}\n}\n";
        fs::write(&path, source).unwrap();

        let config = check(&path).unwrap();
        assert_eq!(config.container_padding, 21.0);
        assert_eq!(fs::read_to_string(&path).unwrap(), source);

        fs::write(&path, "{\n  \"containerPadding\": \"wide\"\n}\n").unwrap();
        let error = check(&path).unwrap_err().to_string();
        assert!(
            error.starts_with(&format!("{}:2:", path.display())),
            "{error}"
        );
        assert!(error.contains("containerPadding"), "{error}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"containerPadding\": \"wide\"\n}\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn discovery_ignores_init_lua_and_reports_shadowed_candidates() {
        let directory = temp_dir("discovery");
        fs::write(directory.join("config.json"), "{}").unwrap();
        fs::write(directory.join("config.yaml"), "{}").unwrap();
        let discovery = discover(&directory);
        let selected = discovery.selected.as_ref().unwrap();
        assert_eq!(selected.path, directory.join("config.yaml"));
        assert_eq!(selected.format.as_str(), "yaml");
        assert_eq!(
            discovery.shadowed,
            vec![super::ConfigCandidate {
                path: directory.join("config.json"),
                format: crate::ConfigFormat::Json,
            }]
        );

        fs::write(directory.join("legacy.lua"), "").unwrap();
        let discovery = discover(&directory);
        assert_eq!(
            discovery.selected.as_ref().unwrap().path,
            directory.join("config.yaml")
        );
        assert_eq!(discovery.shadowed.len(), 1);
        assert_eq!(discovery.legacy_init_lua, None);

        let empty = discover(&directory.join("missing"));
        assert!(empty.selected.is_none());
        assert_eq!(empty.selected_path(), directory.join("missing/config.toml"));
        assert_eq!(empty.legacy_init_lua, None);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_init_lua_is_detected_without_joining_discovery() {
        let directory = temp_dir("legacy-lua");
        let legacy = directory.join("init.lua");
        let source = "containerPadding = 9\n";
        fs::write(&legacy, source).unwrap();

        let discovery = discover(&directory);
        assert_eq!(discovery.legacy_init_lua, Some(legacy.clone()));
        assert!(discovery.selected.is_none());
        assert!(discovery.shadowed.is_empty());
        assert_eq!(discovery.selected_path(), directory.join("config.toml"));
        assert_eq!(fs::read_to_string(&legacy).unwrap(), source);

        fs::write(directory.join("config.toml"), "containerPadding = 6\n").unwrap();
        let discovery = discover(&directory);
        assert_eq!(discovery.legacy_init_lua, Some(legacy.clone()));
        assert_eq!(
            discovery.selected.as_ref().unwrap().path,
            directory.join("config.toml")
        );
        assert_eq!(fs::read_to_string(&legacy).unwrap(), source);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reset_backs_up_existing_bytes_and_writes_the_single_bundled_default() {
        let directory = temp_dir("reset");
        let path = directory.join("spool/config.toml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "containerPadding = 99\n").unwrap();
        fs::write(format!("{}.bak", path.display()), "stale\n").unwrap();

        let report = reset(&path).unwrap();
        assert_eq!(report.path, path);
        assert_eq!(
            report.backup_path,
            Some(PathBuf::from(format!("{}.bak", path.display())))
        );
        assert_eq!(
            fs::read_to_string(format!("{}.bak", path.display())).unwrap(),
            "containerPadding = 99\n"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), bundled_default());
        assert_eq!(check(&path).unwrap().key_bindings.len(), 50);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reset_without_existing_config_creates_only_the_file() {
        let directory = temp_dir("reset-new");
        let path = directory.join("nested/spool/config.toml");
        let report = reset(&path).unwrap();
        assert_eq!(report.backup_path, None);
        assert!(path.exists());
        assert!(!PathBuf::from(format!("{}.bak", path.display())).exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_default_or_failed_backup_touches_nothing() {
        let directory = temp_dir("reset-failure");
        let path = directory.join("config.toml");
        fs::write(&path, "containerPadding = 42\n").unwrap();
        assert!(reset_with_default(&path, None, None).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 42\n"
        );

        let blocker = directory.join("blocked");
        fs::write(&blocker, "not a directory").unwrap();
        let bad_backup = blocker.join("config.toml.bak");
        assert!(reset_with_default(&path, Some(&bad_backup), Some(bundled_default())).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 42\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn startup_uses_bundled_defaults_without_creating_a_missing_file() {
        let directory = temp_dir("startup");
        let path = directory.join("spool/config.toml");
        let config = load_startup(&path);
        assert_eq!(config.key_bindings.len(), 50);
        assert_eq!(config.container_padding, 6.0);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "containerPadding = 30\n").unwrap();
        let config = load_startup(&path);
        assert_eq!(config.container_padding, 30.0);
        assert_eq!(config.key_bindings.len(), 0);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 30\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn startup_invalid_file_uses_the_whole_bundled_default() {
        let directory = temp_dir("fallback");
        let path = directory.join("config.toml");
        fs::write(
            &path,
            "containerPadding = 40\nwindowCornerRadius = 'round'\n",
        )
        .unwrap();
        let config = load_startup(&path);
        assert_eq!(config.container_padding, 6.0);
        assert_eq!(config.key_bindings.len(), 50);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 40\nwindowCornerRadius = 'round'\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn discovery_prefers_toml_over_yaml_and_json() {
        let directory = temp_dir("discovery-toml");
        fs::write(directory.join("config.json"), "{}").unwrap();
        fs::write(directory.join("config.yml"), "{}").unwrap();
        fs::write(directory.join("config.yaml"), "{}").unwrap();
        fs::write(directory.join("config.toml"), "").unwrap();

        let discovery = discover(&directory);
        let selected = discovery.selected.as_ref().unwrap();
        assert_eq!(selected.path, directory.join("config.toml"));
        assert_eq!(selected.format, ConfigFormat::Toml);
        assert_eq!(
            discovery
                .shadowed
                .iter()
                .map(|candidate| candidate.format)
                .collect::<Vec<_>>(),
            vec![ConfigFormat::Yaml, ConfigFormat::Yaml, ConfigFormat::Json]
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn check_reads_toml_and_yaml_and_reports_type_errors_with_positions() {
        let directory = temp_dir("check-toml-yaml");
        for (name, valid) in [
            ("config.toml", "containerPadding = 21\n"),
            ("config.yaml", "containerPadding: 21\n"),
        ] {
            let path = directory.join(name);
            fs::write(&path, valid).unwrap();
            assert_eq!(check(&path).unwrap().container_padding, 21.0);
            assert_eq!(fs::read_to_string(&path).unwrap(), valid);

            let invalid = valid.replace("21", "\"wide\"");
            fs::write(&path, &invalid).unwrap();
            let error = check(&path).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("{}:1:", path.display())),
                "{name}: {error}"
            );
            assert!(error.contains("containerPadding"), "{name}: {error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_toml_and_yaml_fall_back_to_the_whole_bundled_default() {
        let directory = temp_dir("fallback-toml-yaml");
        for (name, source) in [
            (
                "config.toml",
                "containerPadding = 40\nwindowCornerRadius = \"round\"\n",
            ),
            (
                "config.yaml",
                "containerPadding: 40\nwindowCornerRadius: round\n",
            ),
        ] {
            let path = directory.join(name);
            fs::write(&path, source).unwrap();
            let config = load_startup(&path);
            assert_eq!(config.container_padding, 6.0, "{name}");
            assert_eq!(config.key_bindings.len(), 50, "{name}");
            assert_eq!(fs::read_to_string(&path).unwrap(), source, "{name}");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn bundled_default_renders_to_every_format_and_round_trips() {
        let toml_source = bundled_default();
        let toml_document =
            crate::load_document(toml_source, ConfigFormat::Toml, "default.toml").unwrap();
        let toml_value =
            crate::parse::load_value(toml_source, ConfigFormat::Toml, "default.toml").unwrap();

        assert_eq!(bundled_source(ConfigFormat::Toml).unwrap(), toml_source);
        for format in [ConfigFormat::Json, ConfigFormat::Yaml] {
            let rendered = bundled_source(format).unwrap();
            let document = crate::load_document(&rendered, format, "rendered").unwrap();
            assert_eq!(document, toml_document, "{format:?}");
            let value = crate::parse::load_value(&rendered, format, "rendered").unwrap();
            assert_eq!(
                value.canonical_form(),
                toml_value.canonical_form(),
                "{format:?}"
            );
        }
    }

    #[test]
    fn invalid_json_falls_back_to_the_whole_bundled_default() {
        let directory = temp_dir("fallback-json");
        let path = directory.join("config.json");
        fs::write(
            &path,
            "{\n  \"containerPadding\": 40,\n  \"windowCornerRadius\": \"round\"\n}\n",
        )
        .unwrap();
        let config = load_startup(&path);
        assert_eq!(config.container_padding, 6.0);
        assert_eq!(config.key_bindings.len(), 50);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"containerPadding\": 40,\n  \"windowCornerRadius\": \"round\"\n}\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
