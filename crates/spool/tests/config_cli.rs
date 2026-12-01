#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The `windowRules` summary `config effective` appends for the bundled
/// default (no rules configured). Kept in one place so a future summary change
/// updates all three format checks together.
const NO_RULES_SUMMARY: &str = "\nwindowRules: enabled=true adoptExisting=false rules=0\n  (no rules; every window follows the built-in classifier)\n";

const CONFIG_USAGE: &str = "Usage:\n  spool config path      Print the selected config file and its format\n  spool config check     Validate the config without touching any file\n  spool config effective Print the active config file, its format and resolved keybindings\n  spool config reset     Back up the current config and replace it with the bundled default\n  spool config show      Print the bundled default config\n  spool config show --format json|toml|yaml\n                         Render the bundled default in that format\n
Top-level keys that are misspelled are ignored (their defaults stay in\neffect). Check `spool config effective` after editing a key name.\n";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempHome(PathBuf);

impl TempHome {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "spool-config-cli-{name}-{}-{nonce}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn config_path(&self) -> PathBuf {
        self.0.join(".config/spool/config.toml")
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(home: &TempHome, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spool"))
        .args(args)
        .env("CFFIXED_USER_HOME", &home.0)
        .env("HOME", &home.0)
        .env(
            "SPOOL_SOCKET_PATH",
            home.0.join("daemon-is-not-running.sock"),
        )
        .output()
        .unwrap()
}

fn bundled_default() -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/spool-config/resources/default.toml"),
    )
    .unwrap()
}

#[test]
fn path_check_show_and_help_never_require_a_running_daemon() {
    let home = TempHome::new("read-only");
    let path = home.config_path();

    let path_output = run(&home, &["config", "path"]);
    assert!(path_output.status.success());
    assert_eq!(
        String::from_utf8(path_output.stdout).unwrap(),
        format!("{}\nformat: toml\n", path.display())
    );
    assert!(path_output.stderr.is_empty());

    let check_output = run(&home, &["config", "check"]);
    assert_eq!(check_output.status.code(), Some(1));
    assert!(check_output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(check_output.stderr).unwrap(),
        format!("spool: no config file at {}\n", path.display())
    );
    assert!(!path.exists());

    let show_output = run(&home, &["config", "show"]);
    assert!(show_output.status.success());
    assert_eq!(
        String::from_utf8(show_output.stdout).unwrap(),
        bundled_default()
    );
    assert!(show_output.stderr.is_empty());
    assert!(!path.exists());

    for args in [vec!["config"], vec!["config", "unknown"]] {
        let output = run(&home, &args);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(String::from_utf8(output.stdout).unwrap(), CONFIG_USAGE);
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn legacy_init_lua_is_ignored_by_every_config_command() {
    let home = TempHome::new("legacy-lua");
    let legacy = home.0.join(".config/spool/init.lua");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    let legacy_source = "keys = { { chord = \"alt+p\", action = \"quit\" } }\n";
    fs::write(&legacy, legacy_source).unwrap();

    // Only init.lua: no data candidate, yet every config command reports the
    // legacy file once on stderr without promoting it to a candidate.
    let path_output = run(&home, &["config", "path"]);
    assert!(path_output.status.success());
    assert_eq!(
        String::from_utf8(path_output.stdout.clone()).unwrap(),
        format!("{}\nformat: toml\n", home.config_path().display())
    );
    let diagnostic = String::from_utf8(path_output.stderr).unwrap();
    assert!(
        diagnostic.contains(&legacy.display().to_string()),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("Lua config support was removed"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("not read or modified"), "{diagnostic}");
    assert!(
        diagnostic.contains("spool config show --format toml"),
        "{diagnostic}"
    );
    assert!(!diagnostic.contains("config migrate"), "{diagnostic}");
    assert_eq!(diagnostic.lines().count(), 1, "{diagnostic}");

    let check_output = run(&home, &["config", "check"]);
    assert_eq!(check_output.status.code(), Some(1));
    let check_stderr = String::from_utf8(check_output.stderr).unwrap();
    assert!(check_stderr.contains("no config file"), "{check_stderr}");
    assert!(
        check_stderr.contains("Lua config support was removed"),
        "{check_stderr}"
    );

    let effective_without_toml = run(&home, &["config", "effective"]);
    assert_eq!(effective_without_toml.status.code(), Some(1));
    assert!(
        String::from_utf8(effective_without_toml.stderr)
            .unwrap()
            .contains("Lua config support was removed")
    );

    // reset only writes config.toml; the legacy Lua file stays byte-identical.
    let reset_output = run(&home, &["config", "reset"]);
    assert!(reset_output.status.success(), "{reset_output:?}");
    assert_eq!(
        String::from_utf8(reset_output.stdout).unwrap(),
        format!(
            "✅ Reset {} from the bundled default\n   Restart the daemon for it to take effect.\n",
            home.config_path().display()
        )
    );
    assert!(
        String::from_utf8(reset_output.stderr)
            .unwrap()
            .contains("Lua config support was removed")
    );
    assert_eq!(fs::read_to_string(&legacy).unwrap(), legacy_source);
    assert_eq!(
        fs::read_to_string(home.config_path()).unwrap(),
        bundled_default()
    );

    // A real TOML file is the only candidate; the legacy Lua file must not
    // contribute bindings to the effective view and selection stays TOML.
    let config = home.config_path();
    fs::write(&config, "containerPadding = 6\n").unwrap();
    let effective = run(&home, &["config", "effective"]);
    assert!(effective.status.success());
    let stdout = String::from_utf8(effective.stdout).unwrap();
    assert!(stdout.contains(&format!("config: {}\nformat: toml\n", config.display())));
    assert!(!stdout.contains("alt+p"));
    let effective_stderr = String::from_utf8(effective.stderr).unwrap();
    assert!(
        effective_stderr.contains("Lua config support was removed"),
        "{effective_stderr}"
    );
    assert_eq!(effective_stderr.lines().count(), 1, "{effective_stderr}");
    assert_eq!(fs::read_to_string(&legacy).unwrap(), legacy_source);
}

#[test]
fn check_accepts_valid_files_and_rejects_invalid_files_without_rewriting_them() {
    let home = TempHome::new("check");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    fs::write(
        &path,
        r#"containerPadding = 21
keys = [
  { chord = "alt+shift+h", action = "swap", direction = "left" },
]
"#,
    )
    .unwrap();
    let valid = run(&home, &["config", "check"]);
    assert!(valid.status.success());
    assert_eq!(String::from_utf8(valid.stdout).unwrap(), "ok\n");
    assert!(valid.stderr.is_empty());
    let effective = run(&home, &["config", "effective"]);
    assert!(effective.status.success());
    assert_eq!(
        String::from_utf8(effective.stdout.clone()).unwrap(),
        format!(
            "config: {}\nformat: toml\nwindowFrameAnimation: true\nlayoutTransitionAnimation: true\nlayoutTransitionDurationMs: 500\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 1\n  alt+shift+h -> swap direction=left\n{NO_RULES_SUMMARY}",
            path.display()
        )
    );
    assert!(effective.stderr.is_empty());

    // Explicit modes are visible in the effective configuration too; a user
    // returning to the old feel can confirm `instant` without reading source.
    for (value, duration) in [("instant", 250), ("stretch", 120), ("system", 400)] {
        fs::write(
            &path,
            format!("spaceSwitchAnimation = \"{value}\"\nspaceStretchDurationMs = {duration}\n"),
        )
        .unwrap();
        let explicit = run(&home, &["config", "effective"]);
        assert!(explicit.status.success());
        let output = String::from_utf8(explicit.stdout).unwrap();
        assert!(
            output.contains(&format!("spaceSwitchAnimation: {value}\n")),
            "{value}: {output}"
        );
        assert!(
            output.contains(&format!("spaceStretchDurationMs: {duration}\n")),
            "{value}: {output}"
        );
    }

    // The bundled default stays in effect for a file that does not mention
    // the keys, including a misspelled top-level key (ADR-0036).
    fs::write(&path, "spaceSwitchAnimaton = \"instant\"\n").unwrap();
    let ignored = run(&home, &["config", "effective"]);
    assert!(ignored.status.success());
    let ignored = String::from_utf8(ignored.stdout).unwrap();
    assert!(
        ignored.contains("spaceSwitchAnimation: system\n"),
        "{ignored}"
    );
    assert!(
        ignored.contains("spaceStretchDurationMs: 250\n"),
        "{ignored}"
    );

    let invalid_source = "containerPadding = \"wide\"\n";
    fs::write(&path, invalid_source).unwrap();
    let invalid = run(&home, &["config", "check"]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    let stderr = String::from_utf8(invalid.stderr).unwrap();
    assert_eq!(
        stderr,
        format!(
            "spool: {}:1:20: containerPadding: expected a number, found string\n",
            path.display()
        )
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), invalid_source);
}

#[test]
fn reset_reports_the_backup_and_installs_the_single_bundled_default() {
    let home = TempHome::new("reset");
    let path = home.config_path();
    let backup = PathBuf::from(format!("{}.bak", path.display()));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "containerPadding = 99\n").unwrap();

    let output = run(&home, &["config", "reset"]);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "✅ Reset {} from the bundled default\n   Previous config backed up to {}\n   Restart the daemon for it to take effect.\n",
            path.display(),
            backup.display()
        )
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        fs::read_to_string(&backup).unwrap(),
        "containerPadding = 99\n"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), bundled_default());

    let checked = run(&home, &["config", "check"]);
    assert!(checked.status.success());
    assert_eq!(String::from_utf8(checked.stdout).unwrap(), "ok\n");
}

#[test]
fn json_config_is_discovered_with_its_format_and_reports_shadowed_candidates() {
    let home = TempHome::new("json");
    let directory = home.0.join(".config/spool");
    fs::create_dir_all(&directory).unwrap();
    let json_path = directory.join("config.json");
    fs::write(
        &json_path,
        "{\n  \"containerPadding\": 21,\n  \"keys\": [{ \"chord\": \"alt+r\", \"action\": \"reconcile\" }]\n}\n",
    )
    .unwrap();

    let path_output = run(&home, &["config", "path"]);
    assert!(path_output.status.success());
    assert_eq!(
        String::from_utf8(path_output.stdout).unwrap(),
        format!("{}\nformat: json\n", json_path.display())
    );
    assert!(path_output.stderr.is_empty());

    let check_output = run(&home, &["config", "check"]);
    assert!(check_output.status.success());
    assert_eq!(String::from_utf8(check_output.stdout).unwrap(), "ok\n");

    let effective = run(&home, &["config", "effective"]);
    assert!(effective.status.success());
    assert_eq!(
        String::from_utf8(effective.stdout).unwrap(),
        format!(
            "config: {}\nformat: json\nwindowFrameAnimation: true\nlayoutTransitionAnimation: true\nlayoutTransitionDurationMs: 500\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 1\n  alt+r -> reconcile\n{NO_RULES_SUMMARY}",
            json_path.display()
        )
    );

    fs::write(directory.join("config.yaml"), "containerPadding: 7\n").unwrap();
    let shadowed = run(&home, &["config", "path"]);
    assert_eq!(
        String::from_utf8(shadowed.stdout).unwrap(),
        format!(
            "{}\nformat: yaml\n",
            directory.join("config.yaml").display()
        )
    );
    let stderr = String::from_utf8(shadowed.stderr).unwrap();
    assert!(
        stderr.contains(&format!("ignoring {}", json_path.display())),
        "{stderr}"
    );
    assert!(stderr.contains("higher priority"), "{stderr}");
}

#[test]
fn show_renders_the_bundled_default_in_every_format() {
    let home = TempHome::new("show-formats");

    let rejected = run(&home, &["config", "show", "--format", "lua"]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(rejected.stdout.is_empty());
    assert!(
        String::from_utf8(rejected.stderr)
            .unwrap()
            .contains("unknown config format")
    );

    for (format, marker) in [
        ("json", "\"spacePadding\""),
        ("toml", "spacePadding = {"),
        ("yaml", "spacePadding:"),
    ] {
        let output = run(&home, &["config", "show", "--format", format]);
        assert!(output.status.success(), "{format}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains(marker), "{format}: {stdout}");
        assert!(output.stderr.is_empty(), "{format}");
    }

    let unknown = run(&home, &["config", "show", "--format", "xml"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(unknown.stdout.is_empty());
    assert!(
        String::from_utf8(unknown.stderr)
            .unwrap()
            .contains("unknown config format")
    );
}

#[test]
fn toml_and_yaml_configs_are_discovered_and_checked_with_their_formats() {
    let home = TempHome::new("toml-yaml");
    let directory = home.0.join(".config/spool");
    fs::create_dir_all(&directory).unwrap();
    let toml_path = directory.join("config.toml");
    let yaml_path = directory.join("config.yaml");

    fs::write(&toml_path, "containerPadding = 21\n").unwrap();
    fs::write(&yaml_path, "containerPadding: 22\n").unwrap();

    let path_output = run(&home, &["config", "path"]);
    assert_eq!(
        String::from_utf8(path_output.stdout).unwrap(),
        format!("{}\nformat: toml\n", toml_path.display())
    );
    assert!(
        String::from_utf8(path_output.stderr)
            .unwrap()
            .contains(&format!("ignoring {}", yaml_path.display()))
    );

    let check_output = run(&home, &["config", "check"]);
    assert!(check_output.status.success());
    assert_eq!(String::from_utf8(check_output.stdout).unwrap(), "ok\n");

    fs::remove_file(&toml_path).unwrap();
    let effective = run(&home, &["config", "effective"]);
    assert!(effective.status.success());
    assert_eq!(
        String::from_utf8(effective.stdout).unwrap(),
        format!(
            "config: {}\nformat: yaml\nwindowFrameAnimation: true\nlayoutTransitionAnimation: true\nlayoutTransitionDurationMs: 500\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 0\n{NO_RULES_SUMMARY}",
            yaml_path.display()
        )
    );

    fs::write(&yaml_path, "containerPadding: wide\n").unwrap();
    let invalid = run(&home, &["config", "check"]);
    assert_eq!(invalid.status.code(), Some(1));
    let stderr = String::from_utf8(invalid.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("spool: {}:1:", yaml_path.display())),
        "{stderr}"
    );
    assert!(stderr.contains("containerPadding"), "{stderr}");
}

#[test]
fn json_errors_include_the_file_line_and_column() {
    let home = TempHome::new("json-error");
    let directory = home.0.join(".config/spool");
    fs::create_dir_all(&directory).unwrap();
    let json_path = directory.join("config.json");
    fs::write(&json_path, "{\n  \"containerPadding\": \"wide\"\n}\n").unwrap();

    let output = run(&home, &["config", "check"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("spool: {}:2:", json_path.display())),
        "{stderr}"
    );
    assert!(stderr.contains("containerPadding"), "{stderr}");
}

#[test]
fn rules_list_prints_the_effective_order_without_a_daemon() {
    let home = TempHome::new("rules-list");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"
[windowRules]
rules = [
  { name = "first-ignores", match = { appName = "Finder" }, action = { ignore = true } },
  { name = "second-floats", match = { bundleId = "com.example.app" }, action = { floating = true } },
]
"#,
    )
    .unwrap();

    let output = run(&home, &["rules", "list"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("windowRules: enabled=true adoptExisting=false rules=2"),
        "{stdout}"
    );
    let first = stdout.find("1. first-ignores").expect(&stdout);
    let second = stdout.find("2. second-floats").expect(&stdout);
    assert!(first < second, "{stdout}");
    assert!(stdout.contains("appName=\"Finder\" -> ignore"), "{stdout}");
    assert!(
        stdout.contains("bundleId=\"com.example.app\" -> floating"),
        "{stdout}"
    );
    assert_eq!(run(&home, &["rules", "--help"]).status.code(), Some(0));
}

#[test]
fn rules_list_falls_back_to_the_bundled_defaults_as_a_whole() {
    let home = TempHome::new("rules-fallback");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"windowRules = { rules = [ { match = { titleRegex = "([" }, action = { floating = true } } ] }"#,
    )
    .unwrap();

    let output = run(&home, &["rules", "list"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("config error"), "{stderr}");
    assert!(stderr.contains("titleRegex"), "{stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("rules=0"), "{stdout}");
    assert!(stdout.contains("no rules"), "{stdout}");
}
