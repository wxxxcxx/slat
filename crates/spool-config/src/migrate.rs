//! Transitional `init.lua` → `config.toml` migration.
//!
//! This is evaluate-and-render, not an AST translation: the Lua chunk is
//! evaluated to the canonical `ConfigValue` tree, the tree is validated and
//! rendered as TOML, then the rendered text is parsed back with the TOML
//! front-end and checked for exact value equality before anything is written.
//! The old file is only ever read.

use crate::files::{BACKUP_SUFFIX, atomic_write};
use crate::lua::lua_document;
use crate::parse::{ConfigFormat, load_document, load_value};
use crate::render::render;
use crate::validate::validate_document;
use crate::value::{ConfigValue, ValueKind};
use crate::{ConfigError, ConfigFileError};
use std::fs;
use std::path::{Path, PathBuf};

/// What a successful migration reports to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub source: PathBuf,
    pub destination: PathBuf,
    /// Number of top-level fields in the evaluated canonical document.
    pub top_level_keys: usize,
    pub key_bindings: usize,
    pub window_rules: usize,
    pub backup: Option<PathBuf>,
}

/// Migrate one legacy Lua config into a TOML file.
///
/// `force` allows replacing an existing destination, backing its bytes up to
/// `<destination>.bak` first. Nothing is written unless evaluation, validation,
/// rendering and the TOML round-trip all succeed.
pub fn migrate(from: &Path, to: &Path, force: bool) -> Result<MigrationReport, ConfigFileError> {
    let source_name = from
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("init.lua");
    let source = fs::read_to_string(from).map_err(|error| {
        ConfigFileError::new(format!("cannot read {}: {error}", from.display()))
    })?;

    let value = lua_document(&source, source_name).map_err(into_file_error)?;
    let document = validate_document(&value, source_name).map_err(into_file_error)?;
    reject_empty_tables(&value, "")?;

    let rendered = render(&value, ConfigFormat::Toml).map_err(|error| {
        ConfigFileError::new(format!(
            "{source_name}: cannot render the config as TOML: {error}"
        ))
    })?;
    // The renderer's contract is that its output parses back to the same
    // tree. Prove that here, with a distinct source name so any diagnostic
    // from the generated file is recognizable.
    let round_tripped = load_value(&rendered, ConfigFormat::Toml, "migrated config.toml")
        .map_err(into_file_error)?;
    if round_tripped.canonical_form() != value.canonical_form() {
        return Err(ConfigFileError::new(format!(
            "{source_name}: the rendered TOML does not round-trip to the same config value tree; nothing was written"
        )));
    }
    load_document(&rendered, ConfigFormat::Toml, "migrated config.toml")
        .map_err(into_file_error)?;

    let backup = if to.exists() {
        if !force {
            return Err(ConfigFileError::new(format!(
                "{} already exists; use --force to replace it (the old file will be backed up)",
                to.display()
            )));
        }
        let backup = PathBuf::from(format!("{}{BACKUP_SUFFIX}", to.display()));
        let existing = fs::read(to).map_err(|error| {
            ConfigFileError::new(format!(
                "cannot back up {} to {}: {error}",
                to.display(),
                backup.display()
            ))
        })?;
        atomic_write(&backup, &existing).map_err(|error| {
            ConfigFileError::new(format!(
                "cannot back up {} to {}: {error}",
                to.display(),
                backup.display()
            ))
        })?;
        Some(backup)
    } else {
        None
    };

    atomic_write(to, rendered.as_bytes())
        .map_err(|error| ConfigFileError::new(format!("cannot write {}: {error}", to.display())))?;

    Ok(MigrationReport {
        source: from.to_path_buf(),
        destination: to.to_path_buf(),
        top_level_keys: top_level_field_count(&value),
        key_bindings: document.layout.key_bindings.len(),
        window_rules: document.rule_set.rules.len(),
        backup,
    })
}

fn into_file_error(error: ConfigError) -> ConfigFileError {
    ConfigFileError::new(error.to_string())
}

/// `EmptyTable` cannot be rendered in any data format without guessing
/// whether the Lua author meant `{}` or `[]`. Refuse instead of inventing a
/// rule; report the field path so the user can make the intent explicit.
fn reject_empty_tables(value: &ConfigValue, path: &str) -> Result<(), ConfigFileError> {
    match &value.kind {
        ValueKind::EmptyTable => Err(ConfigFileError::new(format!(
            "{path}: an empty Lua table is ambiguous between an empty array and an empty object; the migration cannot represent it in TOML"
        ))),
        ValueKind::Object(entries) => {
            for entry in entries {
                reject_empty_tables(&entry.value, &crate::value::field_path(path, &entry.key))?;
            }
            Ok(())
        }
        ValueKind::Array(values) => {
            for (index, item) in values.iter().enumerate() {
                reject_empty_tables(item, &crate::value::index_path(path, index + 1))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn top_level_field_count(value: &ConfigValue) -> usize {
    match &value.kind {
        ValueKind::Object(entries) => entries.len(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::migrate;
    use crate::parse::{ConfigFormat, load_document};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "spool-migrate-{name}-{}-{nanos}-{counter}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const OWNER_STYLE_SOURCE: &str = r#"
spacePadding = { top = 12, bottom = 12, left = 12, right = 12 }
containerPadding = 6
ratioPresets = { 0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8 }
keys = {
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+h", action = "focusLeft" },
}
windowRules = {
  rules = {
    { name = "finder-floats", match = { appName = "Finder" }, action = { floating = true } },
  },
}
"#;

    fn write_source(dir: &TempDir, source: &str) -> PathBuf {
        let path = dir.path("init.lua");
        fs::write(&path, source).unwrap();
        path
    }

    #[test]
    fn migrate_evaluates_renders_and_round_trips_owner_style_values() {
        let dir = TempDir::new("roundtrip");
        let from = write_source(&dir, OWNER_STYLE_SOURCE);
        let to = dir.path("config.toml");

        let report = migrate(&from, &to, false).unwrap();
        let rendered = fs::read_to_string(&to).unwrap();
        assert!(rendered.contains("ratioPresets = [\n  0.2,\n  0.3333333333333333,"));
        assert!(rendered.contains("0.6666666666666666,"));
        let document = load_document(&rendered, ConfigFormat::Toml, "config.toml").unwrap();
        assert_eq!(document.layout.ratio_presets[1], 1.0 / 3.0);
        assert_eq!(document.layout.ratio_presets[5], 2.0 / 3.0);
        assert_eq!(document.layout.key_bindings.len(), 2);
        assert_eq!(document.rule_set.rules.len(), 1);
        assert_eq!(report.top_level_keys, 5);
        assert_eq!(report.key_bindings, 2);
        assert_eq!(report.window_rules, 1);
        assert_eq!(fs::read(&from).unwrap(), OWNER_STYLE_SOURCE.as_bytes());
        assert_eq!(report.backup, None);
    }

    #[test]
    fn migrate_refuses_to_overwrite_and_backs_up_only_with_force() {
        let dir = TempDir::new("overwrite");
        let from = write_source(&dir, OWNER_STYLE_SOURCE);
        let to = dir.path("config.toml");
        fs::write(&to, "existing = true\n").unwrap();

        let error = migrate(&from, &to, false).unwrap_err().to_string();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(fs::read_to_string(&to).unwrap(), "existing = true\n");
        assert!(!dir.path("config.toml.bak").exists());

        let report = migrate(&from, &to, true).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path("config.toml.bak")).unwrap(),
            "existing = true\n"
        );
        assert_eq!(report.backup, Some(dir.path("config.toml.bak")));
        assert_ne!(fs::read_to_string(&to).unwrap(), "existing = true\n");
    }

    #[test]
    fn migrate_reports_lua_error_locations_and_writes_nothing() {
        let dir = TempDir::new("errors");
        let to = dir.path("config.toml");
        for (source, expected) in [
            ("containerPadding = \n", "init.lua:2"),
            ("assert(false, 'boom')\n", "init.lua:1"),
            ("while true do end\n", "instruction budget"),
            ("keys = {}\n", "keys:"),
        ] {
            let from = write_source(&dir, source);
            let error = migrate(&from, &to, false).unwrap_err().to_string();
            assert!(error.contains(expected), "{source}: {error}");
            assert!(!to.exists(), "{source} wrote a target");
            fs::remove_file(&from).unwrap();
        }
    }

    #[test]
    fn migrate_rejects_values_the_toml_front_end_cannot_read_back() {
        let dir = TempDir::new("roundtrip-reject");
        // Lua accepts a string with a raw control character; the shared TOML
        // string renderer escapes it, so this case still round-trips. A value
        // that cannot round-trip is an empty table, which is refused earlier.
        let from = write_source(&dir, "containerPadding = 6\nkeys = {}\n");
        let to = dir.path("config.toml");
        let error = migrate(&from, &to, false).unwrap_err().to_string();
        assert!(error.contains("keys"), "{error}");
        assert!(!to.exists());
    }

    #[test]
    fn migrate_does_not_create_the_destination_for_a_missing_source() {
        let dir = TempDir::new("missing");
        let to = dir.path("config.toml");
        let error = migrate(Path::new("/nonexistent/spool/init.lua"), &to, false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("cannot read"), "{error}");
        assert!(!to.exists());
    }
}
