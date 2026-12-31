use super::support::{parse, toml};
use slat_platform_api::legacy::{FocusWrapping, LayoutPadding};

#[test]
fn window_frame_animation_defaults_on_and_accepts_both_booleans() {
    assert!(parse("").unwrap().window_frame_animation);
    for source in [
        "windowFrameAnimation = false",
        "windowFrameAnimation = true",
    ] {
        let config = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(
            config.window_frame_animation,
            source.ends_with("true"),
            "{source}"
        );
    }
}

#[test]
fn invalid_window_frame_animation_rejects_the_whole_chunk() {
    let error = parse("windowFrameAnimation = \"false\"\ncontainerPadding = 12\n").unwrap_err();
    assert!(
        error.to_string().contains("windowFrameAnimation"),
        "{error}"
    );
    assert_eq!(
        parse("containerPadding = 12").unwrap().container_padding,
        12.0
    );
}

#[test]
fn layout_transition_animation_defaults_on_and_accepts_both_booleans() {
    assert!(parse("").unwrap().layout_transition_animation);
    for source in [
        "layoutTransitionAnimation = false",
        "layoutTransitionAnimation = true",
    ] {
        let config = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(
            config.layout_transition_animation,
            source.ends_with("true"),
            "{source}"
        );
    }
}

#[test]
fn layout_transition_duration_accepts_its_whole_range() {
    assert_eq!(parse("").unwrap().layout_transition_duration_ms, 700);
    for source in [
        "layoutTransitionDurationMs = 0",
        "layoutTransitionDurationMs = 1000",
    ] {
        let config = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        let expected: u32 = source
            .split('=')
            .next_back()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(config.layout_transition_duration_ms, expected, "{source}");
    }
}

#[test]
fn invalid_layout_transition_values_reject_the_whole_chunk() {
    for source in [
        "layoutTransitionDurationMs = 1001",
        "layoutTransitionDurationMs = -1",
        "layoutTransitionDurationMs = 2.5",
        "layoutTransitionAnimation = \"true\"",
    ] {
        let error = parse(&toml(&format!("{source}\ncontainerPadding = 12\n"))).unwrap_err();
        let key = source.split('=').next().unwrap().trim();
        assert!(error.to_string().contains(key), "{source}: {error}");
    }
    assert_eq!(
        parse("containerPadding = 12").unwrap().container_padding,
        12.0
    );
}

#[test]
fn space_switch_animation_and_duration_accept_boundary_values() {
    for (mode, duration) in [("system", 0), ("stretch", 1000), ("instant", 250)] {
        let source =
            format!("spaceSwitchAnimation = \"{mode}\"\nspaceStretchDurationMs = {duration}\n");
        let config = parse(&source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(config.space_switch_animation.as_str(), mode);
        assert_eq!(config.space_stretch_duration_ms, duration);
    }
}

#[test]
fn invalid_space_switch_values_reject_the_whole_chunk_with_field_and_position() {
    for (key, value, message) in [
        (
            "spaceSwitchAnimation",
            "\"animated\"",
            "expected one of system, stretch, instant, found \"animated\"",
        ),
        (
            "spaceStretchDurationMs",
            "1.5",
            "expected a whole number, found 1.5",
        ),
        (
            "spaceStretchDurationMs",
            "-1",
            "expected an integer from 0 through 1000, found -1",
        ),
        (
            "spaceStretchDurationMs",
            "1001",
            "expected an integer from 0 through 1000, found 1001",
        ),
    ] {
        let source = format!("containerPadding = 12\n{key} = {value}\n");
        let error = parse(&source).unwrap_err().to_string();
        assert!(error.starts_with("config.toml:2:"), "{source}: {error}");
        assert!(error.contains(key), "{source}: {error}");
        assert!(error.contains(message), "{source}: {error}");
    }
}

#[test]
fn container_padding_accepts_zero_and_rejects_invalid_numbers() {
    assert_eq!(
        parse("containerPadding = 0").unwrap().container_padding,
        0.0
    );
    let source = "containerPadding = -1";
    let error = parse(source).unwrap_err();
    assert!(
        error.to_string().contains("containerPadding"),
        "{source}: {error}"
    );
}

#[test]
fn legacy_padding_gap_and_backdrop_spread_are_ignored() {
    let config = parse(
        "padding = { top = 20, bottom = 20, left = 20, right = 20 }\n\
         gap = 40\nbackdropSpread = 9",
    )
    .unwrap();
    assert_eq!(config.space_padding, LayoutPadding::default());
    assert_eq!(config.container_padding, 6.0);
    assert!(config.key_bindings.is_empty());
}

#[test]
fn empty_comment_only_and_unknown_fields_keep_defaults() {
    for source in [
        "",
        "# nothing here\n\n",
        "futureField = 1\nother = { nested = true }",
    ] {
        let config = parse(source).unwrap();
        assert_eq!(config.container_padding, 6.0);
        assert_eq!(config.space_padding, LayoutPadding::default());
        assert!(config.key_bindings.is_empty());
    }
}

#[test]
fn focus_wrapping_accepts_i3_spellings_and_booleans() {
    assert_eq!(
        parse("focusWrapping = \"yes\"").unwrap().focus_wrapping,
        FocusWrapping::On
    );
    assert_eq!(
        parse("focusWrapping = false").unwrap().focus_wrapping,
        FocusWrapping::Off
    );
    assert_eq!(
        parse("focusWrapping = \"workspace\"")
            .unwrap()
            .focus_wrapping,
        FocusWrapping::Workspace
    );
}

#[test]
fn standin_fade_out_defaults_to_500_and_accepts_its_whole_range() {
    assert_eq!(parse("").unwrap().standin_fade_out_duration_ms, 500);
    for (source, expected) in [
        ("standInFadeOutDurationMs = 0", 0),
        ("standInFadeOutDurationMs = 2000", 2000),
    ] {
        let config = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(config.standin_fade_out_duration_ms, expected, "{source}");
    }
}

#[test]
fn invalid_standin_fade_out_values_reject_the_whole_chunk() {
    for source in [
        "standInFadeOutDurationMs = 2001",
        "standInFadeOutDurationMs = -1",
        "standInFadeOutDurationMs = 2.5",
        "standInFadeOutDurationMs = true",
    ] {
        let error = parse(&toml(&format!("{source}\ncontainerPadding = 12\n"))).unwrap_err();
        assert!(
            error.to_string().contains("standInFadeOutDurationMs"),
            "{source}: {error}"
        );
    }
    assert_eq!(
        parse("containerPadding = 12").unwrap().container_padding,
        12.0
    );
}
