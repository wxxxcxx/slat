use std::fs;
use std::path::PathBuf;

use super::support::{NO_RULES_SUMMARY, TempHome, bundled_default, run};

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

    // clap owns the usage text now: a missing or unknown subcommand is exit 1
    // with the group's usage on stderr, never clap's default exit 2.
    for (args, expected) in [
        (vec!["config"], "Usage: spool config"),
        (
            vec!["config", "unknown"],
            "unrecognized subcommand 'unknown'",
        ),
    ] {
        let output = run(&home, &args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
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
            concat!(
                "config: {}\nformat: toml\nwindowFrameAnimation: true\n",
                "layoutTransitionAnimation: true\nlayoutTransitionDurationMs: 700\n",
                "spaceSwitchAnimation: system\nspaceStretchDurationMs: 250\nstandInFadeOutDurationMs: 500\n",
                "focusRing: enabled=true color=accent durationMs=900 strokeWidth=3 outset=3 \
                 glowRadius=6 glowOpacity=0.35 pulseCount=2\n",
                "toast: enabled=true durationMs=800 position=top shadow=true strokeWidth=0 strokeColor=white\n",
                "keys: 1\n  alt+shift+h -> swap direction=left\n{}",
            ),
            path.display(),
            NO_RULES_SUMMARY,
        )
    );
    assert!(effective.stderr.is_empty());

    // Unknown keys at any level only warn: the warning names the key path and
    // goes to stderr, while the rest of the file still applies and `check`
    // exits 0.
    fs::write(&path, "containerPadding = 13\nfutureField = 1\n").unwrap();
    let top_level = run(&home, &["config", "check"]);
    assert_eq!(top_level.status.code(), Some(0), "{top_level:?}");
    assert!(
        String::from_utf8(top_level.stderr)
            .unwrap()
            .contains("futureField: unknown config key"),
        "a top-level unknown key warns"
    );

    fs::write(
        &path,
        "containerPadding = 13\n\
         backdrop = { focus = { glow = \"white\" } }\n\
         keys = [{ chord = \"alt+9\", action = \"maximize\", extra = 1 }]\n\
         windowRules = { rules = [{ typo = 1, match = { appName = \"X\" }, \
         action = { floating = true } }] }\n",
    )
    .unwrap();
    let warned = run(&home, &["config", "check"]);
    assert_eq!(warned.status.code(), Some(0), "{warned:?}");
    assert_eq!(String::from_utf8(warned.stdout).unwrap(), "ok\n");
    let stderr = String::from_utf8(warned.stderr).unwrap();
    for key in [
        "backdrop.focus",
        "keys[1].extra",
        "windowRules.rules[1].typo",
    ] {
        assert!(
            stderr.contains(&format!(": {key}: unknown config key")),
            "{key}: {stderr}"
        );
    }
    let warned = run(&home, &["config", "effective"]);
    assert!(warned.status.success());
    assert!(
        String::from_utf8(warned.stdout)
            .unwrap()
            .contains("keys: 1\n"),
        "the known keys still apply"
    );
    fs::write(&path, "containerPadding = 21\n").unwrap();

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
            concat!(
                "✅ Reset {} from the bundled default\n",
                "   Previous config backed up to {}\n",
                "   Restart the daemon for it to take effect.\n",
            ),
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
