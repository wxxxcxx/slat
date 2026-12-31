use super::discovery::bundled_default;
use crate::ConfigFileError;
use crate::parse::{ConfigDocument, ConfigFormat, bundled_document, load_document};
use slat_platform_api::legacy::LayoutConfig;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const BACKUP_SUFFIX: &str = ".bak";
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetReport {
    pub path: PathBuf,
    pub backup_path: Option<PathBuf>,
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
    // create the file. Only `slat config reset` writes it, because that is the
    // user explicitly asking for it.
    if !path.exists() {
        eprintln!(
            "slat: no config file at {}; using built-in defaults (the file is not created automatically).",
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
        Ok(document) => {
            // The daemon owns stdout; config diagnostics go to stderr, and an
            // unknown key never costs the user the rest of the document.
            report_warnings(&document.warnings);
            document
        }
        Err(error) => {
            eprintln!("slat: config error: {error}; using bundled defaults.");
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

pub(super) fn reset_with_default(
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

/// Print every warning with one `slat: config warning:` prefix.
pub fn report_warnings(warnings: &[crate::ConfigWarning]) {
    for warning in warnings {
        eprintln!("slat: config warning: {warning}; the key is ignored.");
    }
}

fn report_file_failure(path: &Path, reason: &str) {
    eprintln!(
        "slat: config error at {}: {reason}; using bundled defaults.",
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
        ".{file_name}.slat-tmp-{}-{nonce}-{counter}",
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
