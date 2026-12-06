use super::discovery::{bundled_source, discover};
use super::io::{check, load_startup, reset, reset_with_default};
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
        concat!(
            "[windowRules]\nenabled = false\nrules = [{ name = 'x', ",
            "match = { appName = 'X' }, action = { floating = true } }]\n",
        ),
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

/// The daemon startup path keeps a file with unknown keys: the whole document
/// loads, the warnings travel with it, and stderr gets one line each.
#[test]
fn startup_keeps_a_file_with_unknown_keys_and_carries_its_warnings() {
    let directory = temp_dir("startup-warnings");
    let path = directory.join("config.toml");
    fs::write(
        &path,
        "containerPadding = 30\nfocusRing = { enabled = false, glow = 1 }\nfutureField = 1\n",
    )
    .unwrap();
    let document = super::io::load_startup_document(&path);
    assert_eq!(document.layout.container_padding, 30.0);
    assert!(!document.layout.focus_ring.enabled);
    assert_eq!(document.layout.key_bindings.len(), 0);
    let paths: Vec<&str> = document
        .warnings
        .iter()
        .map(crate::ConfigWarning::path)
        .collect();
    assert_eq!(paths, ["focusRing.glow", "futureField"]);
    assert!(
        document
            .warnings
            .iter()
            .all(|warning| warning.file() == path.display().to_string()
                && warning.line().is_some())
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn the_bundled_default_has_no_unknown_keys() {
    let document =
        crate::load_document(bundled_default(), ConfigFormat::Toml, "default.toml").unwrap();
    assert_eq!(document.warnings, Vec::new());
    assert_eq!(
        document.layout.focus_ring,
        spool_domain::FocusRingConfig::default()
    );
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
