use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The `windowRules` summary `config effective` appends for the bundled
/// default (no rules configured). Kept in one place so a future summary change
/// updates all three format checks together.
const NO_RULES_SUMMARY: &str = "\nwindowRules: enabled=true adoptExisting=false rules=0\n  (no rules; every window follows the built-in classifier)\n";

const CONFIG_USAGE: &str = "Usage:\n  spool config path      Print the selected config file and its format\n  spool config check     Evaluate the config without touching any file\n  spool config effective Print the active config file, its format and resolved keybindings\n  spool config reset     Back up the current config and replace it with the bundled default\n  spool config show      Print the bundled default config\n  spool config show --format lua|json|toml|yaml\n                         Render the bundled default in that format\n  spool config migrate [--from PATH] [--to PATH] [--force] [--json]\n                         Transitional: evaluate init.lua and write its values as\n                         config.toml (removed when Lua support is removed)\n
Top-level keys that are misspelled are ignored (their defaults stay in\neffect). Check `spool config effective` after editing a key name.\n";
/// Owner-style legacy config: legacy `padding`, 50 key bindings, `1/3` and
/// `2/3` ratio arithmetic, and a window rule. Uses only actions the current
/// validator still accepts so the migration's value equality is observable.
const MIGRATE_FIXTURE: &str = r#"
-- Spool configuration (owner-style fixture, deterministic copy).
local padding = { top = 12, bottom = 12, left = 12, right = 12 }
spacePadding = padding
gap = 12
loopHz = 60
offscreenCorner = "bottomRight"
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"
ratioPresets = { 0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8 }
keys = {
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+h", action = "focusLeft" },
  { chord = "alt+l", action = "focusRight" },
  { chord = "alt+k", action = "focusUp" },
  { chord = "alt+j", action = "focusDown" },
  { chord = "alt+home", action = "focusFirst" },
  { chord = "alt+end", action = "focusLast" },
  { chord = "alt+f", action = "toggleWindowLayer" },
  { chord = "alt+g", action = "focusOtherLayer" },
  { chord = "alt+enter", action = "maximize" },
  { chord = "alt+0", action = "layoutRatioCycle" },
  { chord = "alt+equal", action = "layoutRatioGrow" },
  { chord = "alt+minus", action = "layoutRatioShrink" },
  { chord = "alt+shift+h", action = "swap", direction = "left" },
  { chord = "alt+shift+l", action = "swap", direction = "right" },
  { chord = "alt+shift+k", action = "swap", direction = "up" },
  { chord = "alt+shift+j", action = "swap", direction = "down" },
  { chord = "alt+shift+home", action = "insertFirst" },
  { chord = "alt+shift+end", action = "insertLast" },
  { chord = "alt+[", action = "switchSpace", direction = "prev" },
  { chord = "alt+]", action = "switchSpace", direction = "next" },
  { chord = "alt+shift+[", action = "moveContainerToSpace", direction = "prev" },
  { chord = "alt+shift+]", action = "moveContainerToSpace", direction = "next" },
  { chord = "alt+1", action = "switchSpace", index = 1 },
  { chord = "alt+2", action = "switchSpace", index = 2 },
  { chord = "alt+3", action = "switchSpace", index = 3 },
  { chord = "alt+4", action = "switchSpace", index = 4 },
  { chord = "alt+5", action = "switchSpace", index = 5 },
  { chord = "alt+6", action = "switchSpace", index = 6 },
  { chord = "alt+7", action = "switchSpace", index = 7 },
  { chord = "alt+8", action = "switchSpace", index = 8 },
  { chord = "alt+9", action = "switchSpace", index = 9 },
  { chord = "alt+shift+1", action = "moveContainerToSpace", index = 1 },
  { chord = "alt+shift+2", action = "moveContainerToSpace", index = 2 },
  { chord = "alt+shift+3", action = "moveContainerToSpace", index = 3 },
  { chord = "alt+shift+4", action = "moveContainerToSpace", index = 4 },
  { chord = "alt+shift+5", action = "moveContainerToSpace", index = 5 },
  { chord = "alt+shift+6", action = "moveContainerToSpace", index = 6 },
  { chord = "alt+shift+7", action = "moveContainerToSpace", index = 7 },
  { chord = "alt+shift+8", action = "moveContainerToSpace", index = 8 },
  { chord = "alt+shift+9", action = "moveContainerToSpace", index = 9 },
  { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" },
  { chord = "ctrl+alt+l", action = "focusDisplay", direction = "right" },
  { chord = "ctrl+alt+k", action = "focusDisplay", direction = "up" },
  { chord = "ctrl+alt+j", action = "focusDisplay", direction = "down" },
  { chord = "ctrl+alt+shift+h", action = "moveContainerToDisplay", direction = "left" },
  { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", direction = "right" },
  { chord = "ctrl+alt+shift+k", action = "moveContainerToDisplay", direction = "up" },
  { chord = "ctrl+alt+shift+j", action = "moveContainerToDisplay", direction = "down" },
  { chord = "ctrl+alt+shift+cmd+q", action = "quit" },
}
windowRules = {
  enabled = true,
  adoptExisting = true,
  rules = {
    { name = "finder-floats", match = { appName = "Finder", titleRegex = " - Finder$" }, action = { floating = true } },
  },
}
"#;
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
        self.0.join(".config/spool/init.lua")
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
            .join("../../crates/spool-config/resources/default.lua"),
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
        format!("{}\nformat: lua\n", path.display())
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
fn check_accepts_valid_files_and_rejects_invalid_files_without_rewriting_them() {
    let home = TempHome::new("check");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    fs::write(
        &path,
        r#"containerPadding = 21
keys = {
  { chord = "alt+shift+h", action = "swap", direction = "left" },
}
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
            "config: {}\nformat: lua\nwindowFrameAnimation: true\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 1\n  alt+shift+h -> swap direction=left\n{NO_RULES_SUMMARY}",
            path.display()
        )
    );
    assert!(effective.stderr.is_empty());

    // Explicit modes are visible in the effective configuration too; a user
    // returning to the old feel can confirm `instant` without reading source.
    for (value, duration) in [("instant", 250), ("stretch", 120), ("system", 400)] {
        fs::write(
            &path,
            format!("spaceSwitchAnimation = '{value}'\nspaceStretchDurationMs = {duration}\n"),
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
    fs::write(&path, "spaceSwitchAnimaton = 'instant'\n").unwrap();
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

    let invalid_source = "containerPadding = 'wide'\n";
    fs::write(&path, invalid_source).unwrap();
    let invalid = run(&home, &["config", "check"]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    let stderr = String::from_utf8(invalid.stderr).unwrap();
    assert_eq!(
        stderr,
        format!(
            "spool: {}: containerPadding: expected a number, found string\n",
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
    fs::write(&path, "gap = 99\n").unwrap();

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
    assert_eq!(fs::read_to_string(&backup).unwrap(), "gap = 99\n");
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
            "config: {}\nformat: json\nwindowFrameAnimation: true\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 1\n  alt+r -> reconcile\n{NO_RULES_SUMMARY}",
            json_path.display()
        )
    );

    let lua_path = directory.join("init.lua");
    fs::write(&lua_path, "containerPadding = 7\n").unwrap();
    let shadowed = run(&home, &["config", "path"]);
    assert_eq!(
        String::from_utf8(shadowed.stdout).unwrap(),
        format!("{}\nformat: lua\n", lua_path.display())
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

    let lua = run(&home, &["config", "show", "--format", "lua"]);
    assert!(lua.status.success());
    assert_eq!(String::from_utf8(lua.stdout).unwrap(), bundled_default());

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
            "config: {}\nformat: yaml\nwindowFrameAnimation: true\nspaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nkeys: 0\n{NO_RULES_SUMMARY}",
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
fn migrate_writes_a_loadable_toml_copy_without_touching_init_lua() {
    let home = TempHome::new("migrate-owner-style");
    let source = home.config_path();
    let target = home.0.join(".config/spool/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, MIGRATE_FIXTURE).unwrap();
    let original = fs::read(&source).unwrap();

    let output = run(
        &home,
        &[
            "config",
            "migrate",
            "--from",
            source.to_str().unwrap(),
            "--to",
            target.to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stdout.contains(&format!(
            "Migrated {} to {}",
            source.display(),
            target.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("Preserved 10 top-level keys (50 keybindings, 1 window rules)"),
        "{stdout}"
    );
    assert!(stdout.contains("source file was not modified"), "{stdout}");
    // The fixture uses `local padding`, so no legacy-global warning is
    // expected; its value is copied into `spacePadding` by Lua itself.
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(fs::read(&source).unwrap(), original);

    let rendered = fs::read_to_string(&target).unwrap();
    assert!(rendered.contains("0.3333333333333333"), "{rendered}");
    assert!(rendered.contains("0.6666666666666666"), "{rendered}");
    assert!(rendered.contains("spacePadding = {"), "{rendered}");
    assert!(rendered.contains("windowRules = {"), "{rendered}");
    assert!(!rendered.contains("padding ="), "{rendered}");

    // The migrated file is a normal config candidate for read-only commands.
    let check = run(&home, &["config", "check"]);
    assert!(check.status.success(), "{check:?}");
    assert_eq!(String::from_utf8(check.stdout).unwrap(), "ok\n");
    let effective = run(&home, &["config", "effective"]);
    assert!(effective.status.success(), "{effective:?}");
    let effective_out = String::from_utf8(effective.stdout).unwrap();
    assert!(effective_out.contains("keys: 50"), "{effective_out}");
    assert!(
        effective_out.contains("windowRules: enabled=true adoptExisting=true rules=1"),
        "{effective_out}"
    );
    assert!(effective_out.contains("finder-floats"), "{effective_out}");
}

#[test]
fn migrate_refuses_an_existing_target_and_backs_it_up_with_force() {
    let home = TempHome::new("migrate-overwrite");
    let source = home.config_path();
    let target = home.0.join(".config/spool/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, "containerPadding = 9\n").unwrap();
    fs::write(&target, "existing = true\n").unwrap();

    let refused = run(
        &home,
        &[
            "config",
            "migrate",
            "--from",
            source.to_str().unwrap(),
            "--to",
            target.to_str().unwrap(),
        ],
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    assert!(
        String::from_utf8(refused.stderr)
            .unwrap()
            .contains("already exists")
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "existing = true\n");
    assert!(!target.with_extension("toml.bak").exists());

    let forced = run(
        &home,
        &[
            "config",
            "migrate",
            "--from",
            source.to_str().unwrap(),
            "--to",
            target.to_str().unwrap(),
            "--force",
        ],
    );
    assert!(forced.status.success(), "{forced:?}");
    assert_eq!(
        fs::read_to_string(home.0.join(".config/spool/config.toml.bak")).unwrap(),
        "existing = true\n"
    );
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "containerPadding = 9\n"
    );
    assert!(
        String::from_utf8(forced.stdout)
            .unwrap()
            .contains("backed up")
    );
}

#[test]
fn migrate_reports_lua_failures_without_writing_the_target() {
    let home = TempHome::new("migrate-errors");
    let source = home.config_path();
    let target = home.0.join(".config/spool/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    for (label, script, expected) in [
        ("syntax", "containerPadding = \n", "init.lua:2"),
        ("runtime", "assert(false, 'boom')\n", "init.lua:1"),
        (
            "budget",
            "while true do end\n",
            "init.lua:1: config evaluation exceeded its instruction budget",
        ),
        ("empty table", "keys = {}\n", "keys:"),
    ] {
        fs::write(&source, script).unwrap();
        let output = run(
            &home,
            &[
                "config",
                "migrate",
                "--from",
                source.to_str().unwrap(),
                "--to",
                target.to_str().unwrap(),
            ],
        );
        assert_eq!(output.status.code(), Some(1), "{label}: {output:?}");
        assert!(output.stdout.is_empty(), "{label}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{label}: {stderr}");
        assert!(!target.exists(), "{label} wrote a target");
    }
}

#[test]
fn migrate_json_summary_reports_the_source_destination_and_key_count() {
    let home = TempHome::new("migrate-json");
    let source = home.config_path();
    let target = home.0.join(".config/spool/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, "containerPadding = 9\nfocusWrapping = \"off\"\n").unwrap();

    let output = run(
        &home,
        &[
            "config",
            "migrate",
            "--from",
            source.to_str().unwrap(),
            "--to",
            target.to_str().unwrap(),
            "--json",
        ],
    );
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("\"topLevelKeys\": 2"), "{stdout}");
    assert!(
        stdout.contains(&format!("\"source\": \"{}\"", source.display())),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("\"destination\": \"{}\"", target.display())),
        "{stdout}"
    );
    assert!(stdout.contains("\"backup\": null"), "{stdout}");
}

#[test]
fn rules_list_prints_the_effective_order_without_a_daemon() {
    let home = TempHome::new("rules-list");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"
windowRules = {
  rules = {
    { name = "first-ignores", match = { appName = "Finder" }, action = { ignore = true } },
    { name = "second-floats", match = { bundleId = "com.example.app" }, action = { floating = true } },
  },
}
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
        r#"windowRules = { rules = { { match = { titleRegex = "([" }, action = { floating = true } } } }"#,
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
