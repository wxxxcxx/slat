use super::super::parse_source;
use super::support::{parse, toml};
use spool_domain::{
    BackdropColor, FocusWrapping, HotkeyCommand, KeyChord, LayoutConfig, LayoutPadding,
    PresentationColor, SpaceStep, SpaceTarget,
};

#[test]
fn bundled_default_has_documented_layout_values_and_default_bindings() {
    let config = parse_source(crate::bundled_default(), "default.toml").unwrap();
    let defaults = LayoutConfig::default();
    assert_eq!(
        config.space_padding,
        LayoutPadding {
            top: 6.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0
        }
    );
    assert_eq!(config.container_padding, 6.0);
    assert_eq!(config.loop_hz, 60);
    assert_eq!(config.floating_move_step, 24.0);
    assert_eq!(config.focus_wrapping, FocusWrapping::Off);
    assert_eq!(config.min_container_size, defaults.min_container_size);
    assert_eq!(config.window_corner_radius, 10.0);
    assert_eq!(config.snapshot_refresh_interval_ms, 500);
    assert_eq!(config.offscreen_corner, defaults.offscreen_corner);
    assert_eq!(config.backdrop, defaults.backdrop);
    assert_eq!(config.standin_controls, defaults.standin_controls);
    assert_eq!(config.ratio_presets, defaults.ratio_presets);
    assert_eq!(config.ratio_step, 0.05);
    assert_eq!(
        config.window_frame_animation,
        defaults.window_frame_animation
    );
    assert_eq!(
        config.layout_transition_animation,
        defaults.layout_transition_animation
    );
    assert_eq!(
        config.layout_transition_duration_ms,
        defaults.layout_transition_duration_ms
    );
    assert_eq!(
        config.space_switch_animation,
        defaults.space_switch_animation
    );
    assert_eq!(
        config.space_stretch_duration_ms,
        defaults.space_stretch_duration_ms
    );
    assert_eq!(
        config.standin_fade_out_duration_ms,
        defaults.standin_fade_out_duration_ms
    );
    assert_eq!(config.standin_fade_out_duration_ms, 500);
    assert_eq!(config.space_switch_animation.as_str(), "system");
    assert_eq!(config.space_stretch_duration_ms, 250);
    assert_eq!(config.key_bindings.len(), 57);
    assert!(config.layout_transition_animation);
    assert_eq!(config.layout_transition_duration_ms, 700);
    let chords = config
        .key_bindings
        .iter()
        .map(|binding| binding.chord.to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        config
            .key_bindings
            .iter()
            .map(|binding| binding.chord)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        57
    );
    for required in [
        "alt+home",
        "alt+end",
        "alt+shift+home",
        "alt+shift+end",
        "alt+leftbracket",
        "alt+rightbracket",
        "alt+shift+leftbracket",
        "alt+shift+rightbracket",
        "alt+0",
        "alt+equal",
        "alt+minus",
        "ctrl+alt+shift+cmd+q",
        "ctrl+alt+n",
        "ctrl+alt+backspace",
        "ctrl+alt+leftbracket",
        "ctrl+alt+rightbracket",
    ] {
        assert!(chords.iter().any(|chord| chord == required), "{required}");
    }
    for removed in ["alt+p", "alt+c", "alt+v", "alt+t"] {
        assert!(!chords.iter().any(|chord| chord == removed));
    }
    for digit in 1..=9 {
        let switch_chord = format!("alt+{digit}");
        assert!(
            config.key_bindings.iter().any(|binding| {
                binding.chord.to_string() == switch_chord
                    && binding.command
                        == HotkeyCommand::SwitchSpace(SpaceTarget::Index(digit as usize))
            }),
            "{switch_chord}"
        );
        let move_chord = format!("alt+shift+{digit}");
        assert!(config.key_bindings.iter().any(|binding| {
            binding.chord.to_string() == move_chord
                && binding.command
                    == HotkeyCommand::MoveContainerToSpace {
                        target: SpaceTarget::Index(digit as usize),
                        follow: false,
                    }
        }));
    }
    assert_eq!(config.key_bindings[0].command, HotkeyCommand::Reconcile);
    for (chord, key_code, step) in [
        ("alt+leftbracket", 33u16, SpaceStep::Prev),
        ("alt+rightbracket", 30u16, SpaceStep::Next),
    ] {
        let binding = config
            .key_bindings
            .iter()
            .find(|binding| binding.chord.to_string() == chord)
            .unwrap_or_else(|| panic!("{chord} binding"));
        assert_eq!(binding.chord.key_code, key_code, "{chord}");
        assert_eq!(
            binding.command,
            HotkeyCommand::SwitchSpace(SpaceTarget::Step(step)),
            "{chord}"
        );
    }
    let backspace = KeyChord::parse("ctrl+alt+backspace").unwrap();
    assert_eq!(backspace.key_code, 51);
    for (chord, expected) in [
        ("ctrl+alt+n", HotkeyCommand::CreateSpace),
        (
            "ctrl+alt+backspace",
            HotkeyCommand::DestroySpace(spool_domain::DestroySpaceTarget::Current),
        ),
        (
            "ctrl+alt+leftbracket",
            HotkeyCommand::MoveSpace(spool_domain::MoveSpaceTarget::Prev),
        ),
        (
            "ctrl+alt+rightbracket",
            HotkeyCommand::MoveSpace(spool_domain::MoveSpaceTarget::Next),
        ),
    ] {
        let binding = config
            .key_bindings
            .iter()
            .find(|binding| binding.chord.to_string() == chord)
            .unwrap_or_else(|| panic!("{chord} binding"));
        assert_eq!(binding.command, expected, "{chord}");
    }
}

#[test]
fn backdrop_defaults_cover_the_resident_states_and_accept_color_strings() {
    let defaults = parse("").unwrap();
    assert_eq!(defaults.backdrop, LayoutConfig::default().backdrop);
    assert!(defaults.backdrop.enabled);
    assert_eq!(
        defaults.backdrop.drag_source,
        LayoutConfig::default().backdrop.drag_source
    );

    let configured = parse(&toml(concat!(
        "backdrop = { enabled = false, dragTarget = { background = \"#11223344\", ",
        "border = \"accent\" }, dragSource = { border = \"#00FF00\" }, ",
        "dragTargetActive = { background = \"accent\" } }",
    )))
    .unwrap();
    assert!(!configured.backdrop.enabled);
    assert_eq!(
        configured.backdrop.drag_target.background,
        BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44)
    );
    assert_eq!(
        configured.backdrop.drag_target.border,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
    assert_eq!(
        configured.backdrop.drag_source.border,
        BackdropColor::Rgba(0x00, 0xFF, 0x00, 0xFF)
    );
    assert_eq!(
        configured.backdrop.drag_target_active.background,
        BackdropColor::Semantic(PresentationColor::Accent)
    );
    assert_eq!(
        configured.backdrop.split_resize,
        LayoutConfig::default().backdrop.split_resize
    );
    assert_eq!(
        configured.backdrop.maximized,
        LayoutConfig::default().backdrop.maximized
    );
    assert_eq!(
        parse(&toml(
            r#"backdrop = { splitResize = { background = "none" } }"#
        ))
        .unwrap()
        .backdrop
        .split_resize
        .background,
        BackdropColor::None
    );
    let partial = parse("backdrop = { maximized = { border = \"#FF3B30\" } }").unwrap();
    assert_eq!(
        partial.backdrop.maximized.border,
        BackdropColor::Rgba(255, 59, 48, 255)
    );
    assert_eq!(partial.backdrop.maximized.background, BackdropColor::None);
    assert_eq!(
        parse(&toml(r#"backdrop = { maximized = { border = "none" } }"#))
            .unwrap()
            .backdrop
            .maximized
            .border,
        BackdropColor::None
    );
}

#[test]
fn standin_controls_default_on_and_accept_each_switch() {
    let default = parse("").unwrap().standin_controls;
    assert_eq!(
        default,
        spool_domain::StandInControlsConfig {
            enabled: true,
            blur: true,
            blur_radius: 6.0,
        }
    );
    let configured = parse("standinControls = { enabled = false, blur = false }")
        .unwrap()
        .standin_controls;
    assert_eq!(
        configured,
        spool_domain::StandInControlsConfig {
            enabled: false,
            blur: false,
            blur_radius: 0.0,
        }
    );
    let partial = parse("standinControls = { blur = false }")
        .unwrap()
        .standin_controls;
    assert_eq!(
        partial,
        spool_domain::StandInControlsConfig {
            enabled: true,
            blur: false,
            blur_radius: 0.0,
        }
    );
}

#[test]
fn standin_blur_accepts_both_the_boolean_and_the_object_form() {
    // Item #159: the historical boolean keeps its meaning, the object form adds
    // the snapshot's blur radius in points.
    let boolean_on = parse("standinControls = { blur = true }")
        .unwrap()
        .standin_controls;
    assert!(boolean_on.blur);
    assert_eq!(
        boolean_on.blur_radius, 6.0,
        "a bare `true` means the default radius"
    );

    let explicit = parse("standinControls = { blur = { enabled = true, radius = 10 } }")
        .unwrap()
        .standin_controls;
    assert!(explicit.blur);
    assert_eq!(explicit.blur_radius, 10.0);

    let off = parse("standinControls = { blur = { enabled = false } }")
        .unwrap()
        .standin_controls;
    assert!(!off.blur, "`enabled` is the band switch");

    let zero = parse("standinControls = { blur = { radius = 0 } }")
        .unwrap()
        .standin_controls;
    assert!(zero.blur, "a radius of 0 keeps the band");
    assert_eq!(zero.blur_radius, 0.0);

    let clamped = parse("standinControls = { blur = { radius = 60 } }")
        .unwrap()
        .standin_controls;
    assert_eq!(
        clamped.blur_radius, 40.0,
        "an oversized radius clamps to the documented maximum"
    );
}

#[test]
fn invalid_standin_control_values_reject_the_whole_config() {
    for source in [
        "standinControls = true",
        "standinControls = { enabled = \"yes\" }",
        "standinControls = { blur = 1 }",
        "standinControls = { blur = { radius = -1 } }",
        "standinControls = { blur = { radius = \"wide\" } }",
        "standinControls = { blur = { enabled = \"on\" } }",
    ] {
        let error = parse(source).unwrap_err();
        assert!(
            error.to_string().contains("standinControls"),
            "{source}: {error}"
        );
    }
}

#[test]
fn invalid_backdrop_values_reject_the_whole_config() {
    for source in [
        "backdrop = true",
        "backdrop = { dragTarget = true }",
        "backdrop = { dragTarget = { border = 1 } }",
        "backdrop = { dragTarget = { border = \"red\" } }",
        "backdrop = { dragTarget = { border = \"#12345\" } }",
        "backdrop = { dragTarget = { border = \"#GGGGGG\" } }",
        "backdrop = { enabled = \"yes\" }",
    ] {
        let error = parse(source).unwrap_err();
        assert!(error.to_string().contains("backdrop"), "{source}: {error}");
    }
}

#[test]
fn loop_hz_defaults_to_60_and_only_accepts_integers_from_1_through_120() {
    assert_eq!(parse("").unwrap().loop_hz, 60);
    assert_eq!(parse("loopHz = 1").unwrap().loop_hz, 1);
    assert_eq!(parse("loopHz = 30").unwrap().loop_hz, 30);
    assert_eq!(parse("loopHz = 120").unwrap().loop_hz, 120);
    for source in ["loopHz = 0", "loopHz = -1", "loopHz = 121", "loopHz = 30.5"] {
        let error = parse(source).unwrap_err();
        assert!(error.to_string().contains("loopHz"), "{source}: {error}");
    }
}

#[test]
fn floating_move_step_defaults_to_24_and_requires_a_finite_positive_number() {
    assert_eq!(parse("").unwrap().floating_move_step, 24.0);
    assert_eq!(
        parse("floatingMoveStep = 13.5").unwrap().floating_move_step,
        13.5
    );
    for source in ["floatingMoveStep = 0", "floatingMoveStep = -1"] {
        let error = parse(source).unwrap_err();
        assert!(
            error.to_string().contains("floatingMoveStep"),
            "{source}: {error}"
        );
    }
}

#[test]
fn ratio_presets_default_to_the_symmetric_list_and_require_ascending_bounded_values() {
    let defaults = LayoutConfig::default();
    assert_eq!(parse("").unwrap().ratio_presets, defaults.ratio_presets);
    assert_eq!(
        parse("ratioPresets = [0.25, 0.5, 0.75]")
            .unwrap()
            .ratio_presets,
        vec![0.25, 0.5, 0.75]
    );
    assert_eq!(
        parse("ratioPresets = [0.3333333333333333]")
            .unwrap()
            .ratio_presets,
        vec![1.0 / 3.0]
    );
    for source in [
        "ratioPresets = []",
        "ratioPresets = [0.5, 0.4]",
        "ratioPresets = [0.2, 0.2]",
        "ratioPresets = [0.09, 0.5]",
        "ratioPresets = [0.5, 0.91]",
        "ratioPresets = [0.2, \"0.5\"]",
        "ratioPresets = 0.5",
        "ratioPresets = { low = 0.2 }",
    ] {
        let error = parse(source).unwrap_err();
        assert!(
            error.to_string().contains("ratioPresets"),
            "{source}: {error}"
        );
    }
}

#[test]
fn ratio_step_defaults_to_five_percent_and_stays_between_zero_and_one() {
    assert_eq!(parse("").unwrap().ratio_step, 0.05);
    assert_eq!(parse("ratioStep = 0.1").unwrap().ratio_step, 0.1);
    for source in [
        "ratioStep = 0",
        "ratioStep = -0.05",
        "ratioStep = 1",
        "ratioStep = 1.5",
    ] {
        let error = parse(source).unwrap_err();
        assert!(error.to_string().contains("ratioStep"), "{source}: {error}");
    }
}

#[test]
fn partial_values_keep_built_in_defaults() {
    let config = parse("spacePadding = { top = 4 }\ncontainerPadding = 10").unwrap();
    assert_eq!(
        config.space_padding,
        LayoutPadding {
            top: 4.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0
        }
    );
    assert_eq!(config.container_padding, 10.0);
    assert_eq!(config.focus_wrapping, FocusWrapping::Off);
    assert_eq!(config.space_switch_animation.as_str(), "system");
    assert_eq!(config.space_stretch_duration_ms, 250);
    assert!(config.key_bindings.is_empty());
}
