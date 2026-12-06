use super::super::{ConfigFormat, load_document};
use super::support::parse;
use spool_domain::{BackdropColor, LayoutConfig, PresentationColor};

/// Every level of the document tolerates an unknown key: the document still
/// loads and the key is reported as a warning with its path and source file.
/// The bundled default covering every supported top-level key is checked in
/// `files::tests::the_bundled_default_has_no_unknown_keys`, so a key missing
/// from `TOP_LEVEL_FIELDS` cannot silently demote itself to a warning.
#[test]
fn unknown_keys_at_every_level_only_warn() {
    for (source, path) in [
        ("containerPadding = 9\nfutureField = 1", "futureField"),
        ("backdrop = { typo = 1 }", "backdrop.typo"),
        (
            "backdrop = { focus = { glow = \"white\" } }",
            "backdrop.focus.glow",
        ),
        (
            "standinControls = { unknown = true }",
            "standinControls.unknown",
        ),
        (
            "keys = [ { chord = 'alt+r', action = 'reconcile', typo = 1 } ]",
            "keys[1].typo",
        ),
        ("windowRules = { typo = 1 }", "windowRules.typo"),
        (
            concat!(
                "windowRules = { rules = [ { match = { appName = 'X', typo = 1 },",
                " action = { floating = true } } ] }",
            ),
            "windowRules.rules[1].match.typo",
        ),
    ] {
        let source = source.replace('\'', "\"");
        let document = load_document(&source, ConfigFormat::Toml, "config.toml")
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        assert!(
            document
                .warnings
                .iter()
                .any(|warning| warning.path() == path),
            "{source}: {:?}",
            document.warnings
        );
        assert!(
            document
                .warnings
                .iter()
                .all(|warning| warning.file() == "config.toml" && warning.position().is_some()),
            "{source}: {:?}",
            document.warnings
        );
    }
    let document = load_document(
        "containerPadding = 9\nfutureField = 1",
        ConfigFormat::Toml,
        "c",
    )
    .unwrap();
    assert_eq!(document.layout.container_padding, 9.0);
}

/// `backdrop.focus` is still a known key on this ticket (ticket 02 deletes
/// its fields and validation, which then routes the key through the generic
/// unknown-key warning). Until then an unknown key nested inside it warns and
/// a bad value inside it still rejects the document.
#[test]
fn a_key_nested_inside_backdrop_focus_warns_while_its_values_stay_strict() {
    let document = load_document(
        "containerPadding = 7\nbackdrop = { focus = { glow = \"white\" } }",
        ConfigFormat::Toml,
        "config.toml",
    )
    .unwrap();
    assert_eq!(document.layout.container_padding, 7.0);
    let paths: Vec<&str> = document
        .warnings
        .iter()
        .map(crate::ConfigWarning::path)
        .collect();
    assert_eq!(paths, ["backdrop.focus.glow"]);

    for source in [
        "backdrop = { focus = { border = \"red\" } }",
        "backdrop = { focus = true }",
    ] {
        assert!(
            load_document(source, ConfigFormat::Toml, "config.toml").is_err(),
            "accepted {source}"
        );
    }
}

/// Known keys keep strict value validation: one bad value rejects the whole
/// document, even when an unknown key sits next to it.
#[test]
fn known_key_value_errors_still_reject_the_document() {
    for source in [
        "containerPadding = \"wide\"",
        "backdrop = { focus = { border = 1 } }",
        "backdrop = { typo = 1, enabled = \"yes\" }",
        "keys = [ { chord = \"alt+1\", action = \"retile\", typo = 1 } ]",
        "focusRing = { durationMs = -1 }",
        "focusRing = { color = \"red\" }",
        "focusRing = { enabled = \"yes\" }",
    ] {
        assert!(
            load_document(source, ConfigFormat::Toml, "config.toml").is_err(),
            "accepted {source}"
        );
    }
}

#[test]
fn focus_ring_defaults_and_parses_its_three_fields() {
    let default = LayoutConfig::default();
    assert!(default.focus_ring.enabled);
    assert_eq!(
        default.focus_ring.color,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
    assert_eq!(default.focus_ring.duration_ms, 380);
    assert_eq!(parse("").unwrap().focus_ring, default.focus_ring);

    let explicit = parse("focusRing = { enabled = false, color = \"#11223380\", durationMs = 0 }")
        .unwrap()
        .focus_ring;
    assert!(!explicit.enabled);
    assert_eq!(explicit.color, BackdropColor::Rgba(0x11, 0x22, 0x33, 0x80));
    assert_eq!(explicit.duration_ms, 0);

    let partial = parse("focusRing = { color = \"label\" }")
        .unwrap()
        .focus_ring;
    assert!(partial.enabled);
    assert_eq!(
        partial.color,
        BackdropColor::Semantic(PresentationColor::Label)
    );
    assert_eq!(partial.duration_ms, 380);
    assert!(parse("focusRing.color = \"none\"").is_err());
}
