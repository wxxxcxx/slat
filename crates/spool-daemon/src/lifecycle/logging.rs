use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA: &str = "lifecycle-shell-v1";

pub(crate) fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    Ok(())
}

pub(crate) fn log_event(log_path: &Path, version: &str, stage: &str, fields: Value) {
    let entry = json!({
        "ts": format!("{:.6}", unix_time()),
        "schema": SCHEMA,
        "subsystem": "com.spool",
        "category": "ipc",
        "version": version,
        "pid": std::process::id(),
        "stage": stage,
        "fields": fields,
    });
    append_json_line(log_path, &entry);
}

fn append_json_line(path: &Path, value: &Value) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut line = serde_json::to_vec(value).unwrap_or_default();
        line.push(b'\n');
        let _ = file.write_all(&line);
    }
}

fn unix_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
