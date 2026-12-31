use super::super::{ConfigFormat, load_document};
use super::support::parse;
use slat_platform_api::legacy::LayoutConfig;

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
    ] {
        assert!(
            load_document(source, ConfigFormat::Toml, "config.toml").is_err(),
            "accepted {source}"
        );
    }
}

#[test]
fn toast_defaults_and_parses_its_three_fields() {
    let default = LayoutConfig::default();
    assert!(default.toast.enabled);
    assert_eq!(default.toast.duration_ms, 800);
    assert_eq!(
        default.toast.position,
        slat_platform_api::legacy::ToastPosition::Center
    );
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
        explicit.position,
        slat_platform_api::legacy::ToastPosition::TopCenter
    );
    assert_eq!(
        parse("toast = { enabled = false, durationMs = 0 }")
            .unwrap()
            .toast
            .position,
        slat_platform_api::legacy::ToastPosition::Center,
        "omitting position uses the built-in Center default"
    );

    let partial = parse("toast = { durationMs = 1200 }").unwrap().toast;
    assert!(partial.enabled);
    assert_eq!(
        partial.position,
        slat_platform_api::legacy::ToastPosition::Center
    );

    for (raw, expected) in [
        (
            "top-left",
            slat_platform_api::legacy::ToastPosition::TopLeft,
        ),
        (
            "top-center",
            slat_platform_api::legacy::ToastPosition::TopCenter,
        ),
        (
            "top-right",
            slat_platform_api::legacy::ToastPosition::TopRight,
        ),
        ("center", slat_platform_api::legacy::ToastPosition::Center),
        (
            "bottom-left",
            slat_platform_api::legacy::ToastPosition::BottomLeft,
        ),
        (
            "bottom-center",
            slat_platform_api::legacy::ToastPosition::BottomCenter,
        ),
        (
            "bottom-right",
            slat_platform_api::legacy::ToastPosition::BottomRight,
        ),
    ] {
        let parsed = parse(&format!("toast = {{ position = \"{raw}\" }}"))
            .unwrap()
            .toast;
        assert_eq!(parsed.position, expected);
    }

    let styled = parse("toast = { shadow = false, stroke = { color = \"accent\", width = 2 } }")
        .unwrap()
        .toast;
    assert!(!styled.shadow);
    assert_eq!(styled.stroke.width, 2.0);
    assert_eq!(
        styled.stroke.color,
        slat_platform_api::legacy::BackdropColor::Semantic(
            slat_platform_api::legacy::PresentationColor::Accent
        )
    );

    let width_only = parse("toast = { stroke = { width = 1.5 } }").unwrap().toast;
    assert_eq!(width_only.stroke.width, 1.5);
    assert_eq!(
        width_only.stroke.color, default.toast.stroke.color,
        "omitting the colour keeps the built-in one"
    );

    for source in [
        "toast = { position = \"middle\" }",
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

/// The flashing focus ring config is retired. A legacy config that still
/// carries `focusRing` loads with its siblings intact and reports the key as
/// an unknown-key warning instead of failing validation.
#[test]
fn a_legacy_focus_ring_key_only_warns_and_keeps_its_siblings() {
    for source in [
        "focusRing = { enabled = false, durationMs = 900 }",
        "focusRing = { color = \"red\" }",
        "focusRing = true",
    ] {
        let document = load_document(
            &format!("containerPadding = 9\n{source}"),
            ConfigFormat::Toml,
            "config.toml",
        )
        .unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(document.layout.container_padding, 9.0, "{source}");
        let paths: Vec<&str> = document
            .warnings
            .iter()
            .map(crate::ConfigWarning::path)
            .collect();
        assert_eq!(paths, ["focusRing"], "{source}");
    }
}
