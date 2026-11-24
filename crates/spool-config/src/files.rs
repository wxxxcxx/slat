use crate::ConfigFileError;
use crate::parse::{parse_bundled_or_default, parse_source};
use spool_domain::LayoutConfig;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const BACKUP_SUFFIX: &str = ".bak";
const DEFAULT_SOURCE: &str = include_str!("../resources/default.lua");
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetReport {
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
}

pub fn bundled_default() -> &'static str {
    DEFAULT_SOURCE
}

pub fn user_config_path() -> PathBuf {
    std::env::var_os("CFFIXED_USER_HOME")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/spool/init.lua")
}

pub fn check(path: &Path) -> Result<LayoutConfig, ConfigFileError> {
    if !path.exists() {
        return Err(ConfigFileError::new(format!(
            "no config file at {}",
            path.display()
        )));
    }
    let source = fs::read_to_string(path).map_err(|error| {
        ConfigFileError::new(format!("config error at {}: {error}", path.display()))
    })?;
    parse_source(&source, "config.lua").map_err(|error| {
        ConfigFileError::new(format!("config error at {}: {error}", path.display()))
    })
}

pub fn reset(path: &Path) -> Result<ResetReport, ConfigFileError> {
    reset_with_default(path, None, Some(bundled_default()))
}

pub fn load_startup(path: &Path) -> LayoutConfig {
    warn_if_legacy_json_exists(path);
    // A missing config is a normal state: run on the bundled defaults and never
    // create the file. Only `spool config reset` writes it, because that is the
    // user explicitly asking for it.
    if !path.exists() {
        eprintln!(
            "spool: no config file at {}; using built-in defaults (the file is not created automatically).",
            path.display()
        );
        return parse_bundled_or_default(Some(bundled_default()));
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            report_file_failure(path, &error.to_string());
            return parse_bundled_or_default(Some(bundled_default()));
        }
    };
    match parse_source(&source, "config.lua") {
        Ok(config) => config,
        Err(error) => {
            report_file_failure(path, &error.to_string());
            parse_bundled_or_default(Some(bundled_default()))
        }
    }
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

fn warn_if_legacy_json_exists(path: &Path) {
    let legacy = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("config.json");
    if legacy.exists() {
        eprintln!(
            "spool: found {} but it is no longer read; the config is now {}",
            legacy.display(),
            path.display()
        );
    }
}

fn report_file_failure(path: &Path, reason: &str) {
    eprintln!(
        "spool: config error at {}: {reason}; using bundled defaults.",
        path.display()
    );
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("init.lua");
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
    use super::{check, load_startup, reset, reset_with_default};
    use crate::bundled_default;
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
        let path = directory.join("init.lua");
        let missing = check(&path).unwrap_err().to_string();
        assert_eq!(missing, format!("no config file at {}", path.display()));
        assert!(!path.exists());

        fs::write(&path, "containerPadding = 21\n").unwrap();
        assert_eq!(check(&path).unwrap().container_padding, 21.0);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 21\n"
        );

        fs::write(&path, "containerPadding = 'wide'\n").unwrap();
        assert!(
            check(&path)
                .unwrap_err()
                .to_string()
                .contains("containerPadding")
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 'wide'\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reset_backs_up_existing_bytes_and_writes_the_single_bundled_default() {
        let directory = temp_dir("reset");
        let path = directory.join("spool/init.lua");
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
        assert_eq!(check(&path).unwrap().key_bindings.len(), 41);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn reset_without_existing_config_creates_only_the_file() {
        let directory = temp_dir("reset-new");
        let path = directory.join("nested/spool/init.lua");
        let report = reset(&path).unwrap();
        assert_eq!(report.backup_path, None);
        assert!(path.exists());
        assert!(!PathBuf::from(format!("{}.bak", path.display())).exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_default_or_failed_backup_touches_nothing() {
        let directory = temp_dir("reset-failure");
        let path = directory.join("init.lua");
        fs::write(&path, "containerPadding = 42\n").unwrap();
        assert!(reset_with_default(&path, None, None).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 42\n"
        );

        let blocker = directory.join("blocked");
        fs::write(&blocker, "not a directory").unwrap();
        let bad_backup = blocker.join("init.lua.bak");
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
        let path = directory.join("spool/init.lua");
        let config = load_startup(&path);
        assert_eq!(config.key_bindings.len(), 41);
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
        let path = directory.join("init.lua");
        fs::write(
            &path,
            "containerPadding = 40\nwindowCornerRadius = 'round'\n",
        )
        .unwrap();
        let config = load_startup(&path);
        assert_eq!(config.container_padding, 6.0);
        assert_eq!(config.key_bindings.len(), 41);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "containerPadding = 40\nwindowCornerRadius = 'round'\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
