use std::fs;

use super::support::{NO_RULES_SUMMARY, TempHome, bundled_default, run};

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
            concat!(
                "config: {}\nformat: json\nwindowFrameAnimation: true\n",
                "layoutTransitionAnimation: true\nlayoutTransitionDurationMs: 700\n",
                "spaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nstandInFadeOutDurationMs: 500\n",
                "focusRing: enabled=true color=accent durationMs=900 strokeWidth=3 outset=3 \
                 glowRadius=6 glowOpacity=0.35 pulseCount=2\n",
                "toast: enabled=true durationMs=800 position=top shadow=true strokeWidth=0 strokeColor=white\n",
                "keys: 1\n  alt+r -> reconcile\n{}",
            ),
            json_path.display(),
            NO_RULES_SUMMARY,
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
            concat!(
                "config: {}\nformat: yaml\nwindowFrameAnimation: true\n",
                "layoutTransitionAnimation: true\nlayoutTransitionDurationMs: 700\n",
                "spaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nstandInFadeOutDurationMs: 500\n",
                "focusRing: enabled=true color=accent durationMs=900 strokeWidth=3 outset=3 \
                 glowRadius=6 glowOpacity=0.35 pulseCount=2\n",
                "toast: enabled=true durationMs=800 position=top shadow=true strokeWidth=0 strokeColor=white\n",
                "keys: 0\n",
                "{}",
            ),
            yaml_path.display(),
            NO_RULES_SUMMARY,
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
