use super::super::{ConfigFormat, load_document, load_from_source, load_value};
use super::support::{PARITY_TOML, PARITY_YAML, parse, parse_value};
use slat_platform_api::legacy::{HotkeyCommand, LayoutConfig, RuleSet};

#[test]
fn load_from_source_falls_back_to_the_bundled_chunk_then_built_in_defaults() {
    let bundled = concat!(
        "containerPadding = 37\nfloatingMoveStep = 31\n",
        "keys = [ { chord = \"cmd+alt+r\", action = \"reconcile\" } ]",
    );
    let config = load_from_source("containerPadding = -1\nfloatingMoveStep = 0", Some(bundled));
    assert_eq!(config.container_padding, 37.0);
    assert_eq!(config.floating_move_step, 31.0);
    assert_eq!(config.key_bindings[0].command, HotkeyCommand::Reconcile);

    let final_fallback = load_from_source("containerPadding = -1", None);
    assert_eq!(final_fallback.container_padding, 6.0);
    assert_eq!(final_fallback.key_bindings.len(), 0);
}

#[test]
fn json_and_toml_documents_are_field_for_field_equal() {
    let from_json = load_document(PARITY_JSON, ConfigFormat::Json, "config.json").unwrap();
    let from_toml = load_document(PARITY_TOML, ConfigFormat::Toml, "config.toml").unwrap();
    assert_eq!(from_json, from_toml);
    assert!(!from_json.rule_set.enabled);
    assert!(from_json.rule_set.adopt_existing);
    assert_eq!(from_json.rule_set.rules.len(), 2);
    assert_eq!(from_json.layout.key_bindings.len(), 2);
}

#[test]
fn json_ignores_unknown_top_level_fields_and_defaults_the_schema_version() {
    let document = load_document(
        "{\"future\": {\"nested\": [1, 2]}, \"containerPadding\": 9}",
        ConfigFormat::Json,
        "config.json",
    )
    .unwrap();
    assert_eq!(document.layout.container_padding, 9.0);
    assert_eq!(document.rule_set, RuleSet::default());
}

#[test]
fn json_unknown_schema_version_rejects_the_document_with_position() {
    let error = load_document("{\"schemaVersion\": 2}", ConfigFormat::Json, "config.json")
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("config.json:1:"), "{error}");
    assert!(error.contains("schemaVersion"), "{error}");
}

#[test]
fn json_errors_carry_line_column_and_field_path() {
    let source = "{\"containerPadding\": \"wide\"\n}";
    let error = load_document(source, ConfigFormat::Json, "config.json")
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("config.json:"), "{error}");
    assert!(error.contains("containerPadding"), "{error}");
    let syntax = load_document("{\"a\": }\n", ConfigFormat::Json, "config.json")
        .unwrap_err()
        .to_string();
    assert!(syntax.starts_with("config.json:1:"), "{syntax}");
}

#[test]
fn unknown_top_level_fields_are_ignored_everywhere() {
    let config = parse("futureField = { nested = true }\ncontainerPadding = 9").unwrap();
    assert_eq!(config.container_padding, 9.0);
    for source in [
        "keys = [ { chord = 'alt+r', action = 'reconcile', typo = 1 } ]",
        "windowRules = { typo = 1 }",
    ] {
        assert!(parse(&source.replace('\'', "\"")).is_ok(), "{source}");
    }
}

/// Every front-end reports the same unknown key the same way: same path, and
/// a position inside the source file.
#[test]
fn each_front_end_warns_about_a_typo_in_its_own_positioning() {
    for (format, source, name, position) in [
        (
            ConfigFormat::Json,
            "{\"containerPadding\": 9, \"typo\": 1}",
            "config.json",
            "config.json:1:",
        ),
        (
            ConfigFormat::Toml,
            "containerPadding = 9\ntypo = 1\n",
            "config.toml",
            "config.toml:2:",
        ),
        (
            ConfigFormat::Yaml,
            "containerPadding: 9\ntypo: 1\n",
            "config.yaml",
            "config.yaml:2:",
        ),
    ] {
        let document = load_document(source, format, name).unwrap();
        assert_eq!(document.layout.container_padding, 9.0, "{name}");
        assert_eq!(document.warnings.len(), 1, "{name}");
        let warning = &document.warnings[0];
        assert_eq!(warning.path(), "typo", "{name}");
        assert!(warning.position().is_some(), "{name}: {warning}");
        assert!(
            warning.to_string().starts_with(position),
            "{name}: {warning}"
        );
        assert!(
            warning.to_string().ends_with(": typo: unknown config key"),
            "{name}"
        );
    }
}

#[test]
fn json_toml_and_yaml_produce_the_same_config_value_tree() {
    let expected_value = parse_value(PARITY_TOML, ConfigFormat::Toml, "config.toml");
    for (format, source) in [
        (ConfigFormat::Json, PARITY_JSON),
        (ConfigFormat::Toml, PARITY_TOML),
        (ConfigFormat::Yaml, PARITY_YAML),
    ] {
        let value = load_value(source, format, "config").unwrap();
        assert_eq!(
            value.canonical_form(),
            expected_value,
            "{}",
            format.as_str()
        );
    }
}

#[test]
fn json_toml_and_yaml_documents_are_field_for_field_equal() {
    let expected = load_document(PARITY_TOML, ConfigFormat::Toml, "config.toml").unwrap();
    for (format, source) in [
        (ConfigFormat::Json, PARITY_JSON),
        (ConfigFormat::Toml, PARITY_TOML),
        (ConfigFormat::Yaml, PARITY_YAML),
    ] {
        let document = load_document(source, format, "config").unwrap_or_else(|error| {
            panic!("{}: {error}", format.as_str());
        });
        assert_eq!(document, expected, "{}", format.as_str());
    }
    assert!(!expected.rule_set.enabled);
    assert!(expected.rule_set.adopt_existing);
    assert_eq!(expected.rule_set.rules.len(), 2);
    assert_eq!(
        expected.rule_set.rules[0].name.as_deref(),
        Some("finder-floats")
    );
    assert_eq!(
        expected.rule_set.rules[0].action,
        slat_platform_api::legacy::RuleAction::Floating
    );
    assert_eq!(expected.layout.key_bindings.len(), 2);
    assert_eq!(expected.layout.space_switch_animation.as_str(), "stretch");
    assert_eq!(expected.layout.space_stretch_duration_ms, 120);
}

#[test]
fn invalid_space_switch_values_reject_each_format_and_fall_back_to_the_bundled_default() {
    for (format, source, path) in [
        (
            ConfigFormat::Json,
            "{\"spaceSwitchAnimation\": \"animated\"}",
            "spaceSwitchAnimation",
        ),
        (
            ConfigFormat::Toml,
            "spaceSwitchAnimation = \"animated\"\n",
            "spaceSwitchAnimation",
        ),
        (
            ConfigFormat::Yaml,
            "spaceSwitchAnimation: animated\n",
            "spaceSwitchAnimation",
        ),
        (
            ConfigFormat::Json,
            "{\"spaceStretchDurationMs\": 1001}",
            "spaceStretchDurationMs",
        ),
        (
            ConfigFormat::Toml,
            "spaceStretchDurationMs = 1001\n",
            "spaceStretchDurationMs",
        ),
        (
            ConfigFormat::Yaml,
            "spaceStretchDurationMs: 1001\n",
            "spaceStretchDurationMs",
        ),
    ] {
        let name = format!("config.{}", format.as_str());
        let error = load_document(source, format, &name)
            .unwrap_err()
            .to_string();
        assert!(error.contains(path), "{source}: {error}");

        let directory = std::env::temp_dir().join(format!(
            "slat-animation-fallback-{}-{}-{}",
            std::process::id(),
            format.as_str(),
            path
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join(format!("config.{}", format.as_str()));
        std::fs::write(&file, source).unwrap();
        let config = crate::load_startup_document(&file).layout;
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(config.container_padding, 6.0, "{source}");
        assert_eq!(config.space_switch_animation.as_str(), "system", "{source}");
        assert_eq!(config.space_stretch_duration_ms, 250, "{source}");
    }
}

#[test]
fn canonical_format_space_switch_errors_carry_line_column_and_path() {
    for (format, source, position, path) in [
        (
            ConfigFormat::Json,
            "{\n  \"spaceSwitchAnimation\": \"animated\"\n}\n",
            "config.json:2:",
            "spaceSwitchAnimation",
        ),
        (
            ConfigFormat::Toml,
            "spaceStretchDurationMs = 1001\n",
            "config.toml:1:",
            "spaceStretchDurationMs",
        ),
        (
            ConfigFormat::Yaml,
            "spaceStretchDurationMs: -1\n",
            "config.yaml:1:",
            "spaceStretchDurationMs",
        ),
    ] {
        let name = format!("config.{}", format.as_str());
        let error = load_document(source, format, &name)
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(position), "{source}: {error}");
        assert!(error.contains(path), "{source}: {error}");
    }
}

#[test]
fn misspelled_top_level_space_switch_key_is_ignored_and_defaults() {
    for (format, source) in [
        (ConfigFormat::Json, "{\"spaceSwitchAnimaton\": \"instant\"}"),
        (ConfigFormat::Toml, "spaceSwitchAnimaton = \"instant\"\n"),
        (ConfigFormat::Yaml, "spaceSwitchAnimaton: instant\n"),
    ] {
        let config = load_document(source, format, "config").unwrap_or_else(|error| {
            panic!("{}: {error}", format.as_str());
        });
        assert_eq!(config.layout.space_switch_animation.as_str(), "system");
        assert_eq!(config.layout.space_stretch_duration_ms, 250);
    }
}

#[test]
fn toml_errors_carry_line_column_and_field_path() {
    for (source, position, path) in [
        (
            "containerPadding = \"wide\"\n",
            "config.toml:1:",
            "containerPadding",
        ),
        ("schemaVersion = 2\n", "config.toml:1:", "schemaVersion"),
    ] {
        let error = load_document(source, ConfigFormat::Toml, "config.toml")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(position), "{source}: {error}");
        assert!(error.contains(path), "{source}: {error}");
    }

    let syntax = load_document("containerPadding = \n", ConfigFormat::Toml, "config.toml")
        .unwrap_err()
        .to_string();
    assert!(syntax.starts_with("config.toml:1:"), "{syntax}");
}

#[test]
fn yaml_errors_carry_line_column_and_field_path() {
    for (source, position, path) in [
        (
            "containerPadding: wide\n",
            "config.yaml:1:",
            "containerPadding",
        ),
        ("schemaVersion: 2\n", "config.yaml:1:", "schemaVersion"),
        (
            "containerPadding: 1\ncontainerPadding: 2\n",
            "config.yaml:2:",
            "duplicate object field",
        ),
    ] {
        let error = load_document(source, ConfigFormat::Yaml, "config.yaml")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(position), "{source}: {error}");
        assert!(error.contains(path), "{source}: {error}");
    }

    let syntax = load_document("keys: [\n", ConfigFormat::Yaml, "config.yaml")
        .unwrap_err()
        .to_string();
    assert!(syntax.starts_with("config.yaml:"), "{syntax}");
}

#[test]
fn toml_and_yaml_ignore_unknown_top_level_fields() {
    for (format, source) in [
        (
            ConfigFormat::Toml,
            "future = { nested = true }\ncontainerPadding = 9\n",
        ),
        (
            ConfigFormat::Yaml,
            "future: { nested: true }\ncontainerPadding: 9\n",
        ),
    ] {
        let document = load_document(source, format, "config").unwrap();
        assert_eq!(document.layout.container_padding, 9.0);
        assert_eq!(document.rule_set, RuleSet::default());
    }
}

#[test]
fn empty_toml_and_yaml_documents_keep_every_default() {
    for format in [ConfigFormat::Toml, ConfigFormat::Yaml] {
        let document = load_document("", format, "config").unwrap();
        assert_eq!(
            document.layout,
            LayoutConfig::default(),
            "{}",
            format.as_str()
        );
        assert_eq!(document.rule_set, RuleSet::default(), "{}", format.as_str());
    }
}

const PARITY_JSON: &str = r##"
{
  "schemaVersion": 1,
  "spacePadding": { "top": 4, "bottom": 6, "left": 8, "right": 10 },
  "containerPadding": 12.5,
  "loopHz": 30,
  "floatingMoveStep": 13,
  "offscreenCorner": "left",
  "snapshotRefreshIntervalMs": 250,
  "minContainerSize": { "width": 100, "height": 120 },
  "windowCornerRadius": 8,
  "focusWrapping": "workspace",
  "backdrop": { "enabled": false, "dragTarget": { "background": "#11223344", "border": "accent" } },
  "standinControls": { "enabled": false },
  "ratioPresets": [0.2, 0.3333333333333333, 0.5, 0.8],
  "ratioStep": 0.1,
  "spaceSwitchAnimation": "stretch",
  "spaceStretchDurationMs": 120,
  "keys": [
    { "chord": "alt+r", "action": "reconcile" },
    { "chord": "alt+1", "action": "switchSpace", "index": 2 }
  ],
  "windowRules": {
    "enabled": false,
    "adoptExisting": true,
    "rules": [
      {
        "name": "finder-floats",
        "match": { "appName": "Finder", "titleRegex": " - Finder$" },
        "action": { "floating": true }
      },
      {
        "match": { "bundleId": "com.apple.systempreferences" },
        "action": { "ignore": true }
      }
    ]
  }
}
"##;
