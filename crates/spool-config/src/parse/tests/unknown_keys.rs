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
        // The Focus Backdrop is gone: the retired key only warns, whatever it
        // contains, and never reaches value validation.
        (
            "backdrop = { focus = { border = \"red\" } }",
            "backdrop.focus",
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

/// The Focus Backdrop is retired. A user config that still carries
/// `backdrop.focus` loads with every other value intact and reports the key
/// once through the generic unknown-key warning; its contents are never
/// validated, so a value that used to reject the document now only warns.
#[test]
fn a_legacy_backdrop_focus_key_only_warns_and_keeps_its_siblings() {
    for source in [
        "backdrop = { focus = true }",
        "backdrop = { focus = { glow = \"white\" } }",
        "backdrop = { focus = { border = \"red\" } }",
    ] {
        let document = load_document(
            &format!("containerPadding = 7\n{source}"),
            ConfigFormat::Toml,
            "config.toml",
        )
        .unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(document.layout.container_padding, 7.0, "{source}");
        let paths: Vec<&str> = document
            .warnings
            .iter()
            .map(crate::ConfigWarning::path)
            .collect();
        assert_eq!(paths, ["backdrop.focus"], "{source}");
    }
}

/// Known keys keep strict value validation: one bad value rejects the whole
/// document, even when an unknown key sits next to it.
#[test]
fn known_key_value_errors_still_reject_the_document() {
    for source in [
        "containerPadding = \"wide\"",
        "backdrop = { dragTarget = { border = 1 } }",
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
    assert_eq!(default.focus_ring.duration_ms, 900);
    assert_eq!(parse("").unwrap().focus_ring, default.focus_ring);

    let explicit = parse("focusRing = { enabled = false, color = \"#11223380\", durationMs = 0 }")
        .unwrap()
        .focus_ring;
    assert!(!explicit.enabled);
    assert_eq!(explicit.color, BackdropColor::Rgba(0x11, 0x22, 0x33, 0x80));
    assert_eq!(explicit.duration_ms, 0);

    // A document from the previous build writes only these three fields; every
    // appearance and rhythm value falls back to its default.
    let partial = parse("focusRing = { color = \"label\" }")
        .unwrap()
        .focus_ring;
    assert!(partial.enabled);
    assert_eq!(
        partial.color,
        BackdropColor::Semantic(PresentationColor::Label)
    );
    assert_eq!(partial.duration_ms, 900);
    assert!(parse("focusRing.color = \"none\"").is_err());
}

#[test]
fn focus_ring_parses_every_configurable_value() {
    // The five appearance/rhythm values a document may omit.
    let default = LayoutConfig::default().focus_ring;
    assert_eq!(default.stroke_width, 3.0);
    assert_eq!(default.outset, 3.0);
    assert_eq!(default.glow_radius, 6.0);
    assert_eq!(default.glow_opacity, 0.35);
    assert_eq!(default.pulse_count, 2);
    assert_eq!(
        parse("focusRing = { pulseCount = 2 }").unwrap().focus_ring,
        default
    );

    assert_eq!(
        parse("focusRing = { durationMs = 380 }")
            .unwrap()
            .focus_ring
            .duration_ms,
        380
    );
    let explicit = parse(
        "focusRing = { durationMs = 500, strokeWidth = 6.5, outset = 2.0, \
         glowRadius = 4.0, glowOpacity = 1.0, pulseCount = 0 }",
    )
    .unwrap()
    .focus_ring;
    assert_eq!(explicit.duration_ms, 500);
    assert_eq!(explicit.stroke_width, 6.5);
    assert_eq!(explicit.outset, 2.0);
    assert_eq!(explicit.glow_radius, 4.0);
    assert_eq!(explicit.glow_opacity, 1.0);
    assert_eq!(explicit.pulse_count, 0);
    assert!(explicit.enabled);
}

#[test]
fn focus_ring_refuses_out_of_range_numbers() {
    for source in [
        "focusRing = { strokeWidth = -1.0 }",
        "focusRing = { outset = -1.0 }",
        "focusRing = { glowRadius = -1.0 }",
        "focusRing = { glowOpacity = 1.5 }",
        "focusRing = { glowOpacity = -0.1 }",
        "focusRing = { pulseCount = -1 }",
        "focusRing = { pulseCount = 1.5 }",
        "focusRing = { strokeWidth = \"thick\" }",
        // 9 pulses would be 18 keyframes per ring, materialised on the AppKit
        // main thread at every focus change; the cap is 8.
        "focusRing = { pulseCount = 9 }",
        "focusRing = { pulseCount = 1000000 }",
    ] {
        assert!(parse(source).is_err(), "accepted {source}");
    }
}

#[test]
fn focus_ring_accepts_a_pulse_count_at_the_cap() {
    let config = parse("focusRing = { pulseCount = 8 }").unwrap().focus_ring;
    assert_eq!(config.pulse_count, 8, "the cap itself is a legal value");
}

#[test]
fn toast_defaults_and_parses_its_three_fields() {
    let default = LayoutConfig::default();
    assert!(default.toast.enabled);
    assert_eq!(default.toast.duration_ms, 800);
    assert_eq!(default.toast.position, spool_domain::ToastPosition::Top);
    assert!(default.toast.shadow, "the plate shadow is on by default");
    assert_eq!(
        default.toast.stroke.width, 0.0,
        "the stroke is off by default"
    );
    assert_eq!(parse("").unwrap().toast, default.toast);

    let explicit = parse("toast = { enabled = false, durationMs = 0, position = \"top\" }")
        .unwrap()
        .toast;
    assert!(!explicit.enabled);
    assert_eq!(explicit.duration_ms, 0);
    assert_eq!(
        explicit,
        parse("toast = { enabled = false, durationMs = 0 }")
            .unwrap()
            .toast,
        "old configs without shadow/stroke keep the built-in style"
    );

    let partial = parse("toast = { durationMs = 1200 }").unwrap().toast;
    assert!(partial.enabled);
    assert_eq!(partial.position, spool_domain::ToastPosition::Top);

    let styled = parse("toast = { shadow = false, stroke = { color = \"accent\", width = 2 } }")
        .unwrap()
        .toast;
    assert!(!styled.shadow);
    assert_eq!(styled.stroke.width, 2.0);
    assert_eq!(
        styled.stroke.color,
        spool_domain::BackdropColor::Semantic(spool_domain::PresentationColor::Accent)
    );

    let width_only = parse("toast = { stroke = { width = 1.5 } }").unwrap().toast;
    assert_eq!(width_only.stroke.width, 1.5);
    assert_eq!(
        width_only.stroke.color, default.toast.stroke.color,
        "omitting the colour keeps the built-in one"
    );

    for source in [
        "toast = { position = \"center\" }",
        "toast = { position = \"bottom\" }",
        "toast = { durationMs = -1 }",
        "toast = { enabled = \"yes\" }",
        "toast = { shadow = \"yes\" }",
        "toast = { stroke = \"x\" }",
        "toast = { stroke.width = -1 }",
        "toast = { stroke.color = \"none\" }",
        "toast = { stroke.width = \"thick\" }",
    ] {
        assert!(
            parse(source).is_err(),
            "accepted an illegal Toast setting: {source}"
        );
    }
}

/// The whole-snapshot blur was removed in Item 202. An older config that still
/// carries `standinControls.blur` (boolean or the historical object form) loads
/// with an unknown-key warning and keeps its sibling values.
#[test]
fn a_legacy_standin_blur_key_only_warns_and_keeps_its_siblings() {
    for source in [
        "standinControls = { enabled = false, blur = true }",
        "standinControls = { blur = { enabled = true, radius = 10 } }",
    ] {
        let document = load_document(source, ConfigFormat::Toml, "config.toml")
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        let paths: Vec<&str> = document
            .warnings
            .iter()
            .map(crate::ConfigWarning::path)
            .collect();
        assert_eq!(paths, ["standinControls.blur"], "{source}");
    }
    let document = load_document(
        "standinControls = { enabled = false, blur = true }",
        ConfigFormat::Toml,
        "config.toml",
    )
    .unwrap();
    assert!(!document.layout.standin_controls.enabled);
}
