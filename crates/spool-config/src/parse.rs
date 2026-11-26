use crate::ConfigError;
use crate::json::parse_json;
use crate::lua::lua_document;
use crate::toml::parse_toml;
use crate::validate::validate_document;
use crate::value::ConfigValue;
use crate::yaml::parse_yaml;
use spool_domain::{LayoutConfig, RuleSet};
use std::path::Path;

/// A config front-end supported by the canonical document pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Lua,
    Json,
    Toml,
    Yaml,
}

impl ConfigFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lua => "lua",
            Self::Json => "json",
            Self::Toml => "toml",
            Self::Yaml => "yaml",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::from_name(&extension)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "lua" => Some(Self::Lua),
            "json" => Some(Self::Json),
            "toml" => Some(Self::Toml),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    pub(crate) fn from_file_name(name: &str) -> Option<Self> {
        Self::from_path(Path::new(name))
    }
}

/// The validated canonical config document.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigDocument {
    pub layout: LayoutConfig,
    pub rule_set: RuleSet,
}

impl ConfigDocument {
    pub(crate) fn built_in() -> Self {
        Self {
            layout: LayoutConfig::default(),
            rule_set: RuleSet::default(),
        }
    }
}

/// Parse one front-end into the canonical tree and run the single validator.
///
/// `source_name` becomes the position prefix in every error: a `file:line:col`
/// prefix for JSON and the chunk name for Lua.
pub fn load_document(
    source: &str,
    format: ConfigFormat,
    source_name: &str,
) -> Result<ConfigDocument, ConfigError> {
    let value = load_value(source, format, source_name)?;
    validate_document(&value, source_name)
}

/// Parse one front-end into the canonical tree without validating it.
///
/// `config show --format` uses this to render the bundled Lua default into
/// another format without a second runtime default.
pub(crate) fn load_value(
    source: &str,
    format: ConfigFormat,
    source_name: &str,
) -> Result<ConfigValue, ConfigError> {
    match format {
        ConfigFormat::Lua => lua_document(source, source_name),
        ConfigFormat::Json => parse_json(source, source_name),
        ConfigFormat::Toml => parse_toml(source, source_name),
        ConfigFormat::Yaml => parse_yaml(source, source_name),
    }
}

pub fn parse_source(source: &str, chunk_name: &str) -> Result<LayoutConfig, ConfigError> {
    load_document(source, ConfigFormat::Lua, chunk_name).map(|document| document.layout)
}

pub fn parse_bindings(source: &str) -> Result<Vec<spool_domain::KeyBinding>, ConfigError> {
    Ok(parse_source(source, "config.lua")?.key_bindings)
}

pub fn load_from_source(source: &str, bundled_source: Option<&str>) -> LayoutConfig {
    match parse_source(source, "config.lua") {
        Ok(config) => config,
        Err(error) => {
            eprintln!("spool: config error: {error}; using bundled defaults.");
            parse_bundled_or_default(bundled_source)
        }
    }
}

pub(crate) fn parse_bundled_or_default(bundled_source: Option<&str>) -> LayoutConfig {
    bundled_document(bundled_source).layout
}

pub(crate) fn bundled_document(bundled_source: Option<&str>) -> ConfigDocument {
    let Some(bundled_source) = bundled_source else {
        eprintln!(
            "spool: bundled default error: the bundled default configuration is missing; using built-in defaults."
        );
        return ConfigDocument::built_in();
    };
    match load_document(bundled_source, ConfigFormat::Lua, "default.lua") {
        Ok(document) => document,
        Err(error) => {
            eprintln!("spool: bundled default error: {error}; using built-in defaults.");
            ConfigDocument::built_in()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConfigFormat, load_document, load_from_source, load_value, parse_bindings, parse_source,
    };
    use spool_domain::{
        BackdropColor, DisplayId, DisplayTarget, FocusDirection, FocusWrapping, HotkeyCommand,
        KeyModifiers, LayoutConfig, LayoutPadding, PresentationColor, RuleSet, SpaceId, SpaceStep,
        SpaceTarget,
    };

    #[test]
    fn bundled_default_has_documented_layout_values_and_default_bindings() {
        let config = parse_source(crate::bundled_default(), "config.lua").unwrap();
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
        assert_eq!(config.ratio_presets, defaults.ratio_presets);
        assert_eq!(config.ratio_step, 0.05);
        assert_eq!(
            config.space_switch_animation,
            defaults.space_switch_animation
        );
        assert_eq!(
            config.space_stretch_duration_ms,
            defaults.space_stretch_duration_ms
        );
        assert_eq!(config.space_switch_animation.as_str(), "system");
        assert_eq!(config.space_stretch_duration_ms, 250);
        assert_eq!(config.key_bindings.len(), 50);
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
            50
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
            assert!(
                config.key_bindings.iter().any(|binding| {
                    binding.chord.to_string() == move_chord
                        && binding.command
                            == HotkeyCommand::MoveContainerToSpace {
                                target: SpaceTarget::Index(digit as usize),
                                follow: false,
                            }
                }),
                "{move_chord}"
            );
        }
        assert_eq!(config.key_bindings[0].command, HotkeyCommand::Reconcile);
        // The bracket shortcuts are physical key codes, so Option+[ / Option+]
        // still match even though the typed characters become “ and ‘.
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
    }

    #[test]
    fn backdrop_defaults_reproduce_the_focus_bubble_and_accept_color_strings() {
        let defaults = parse_source("", "config.lua").unwrap();
        assert_eq!(defaults.backdrop, LayoutConfig::default().backdrop);
        assert!(defaults.backdrop.enabled);
        assert_eq!(defaults.backdrop.focus.background, BackdropColor::None);
        assert_eq!(
            defaults.backdrop.focus.border,
            BackdropColor::Semantic(PresentationColor::White)
        );

        let configured = parse_source(
            r##"backdrop = { enabled = false, focus = { background = "#11223344", border = "accent" }, dragSource = { border = "#00FF00" }, dragTargetActive = { background = "accent" } }"##,
            "config.lua",
        )
        .unwrap();
        assert!(!configured.backdrop.enabled);
        assert_eq!(
            configured.backdrop.focus.background,
            BackdropColor::Rgba(0x11, 0x22, 0x33, 0x44)
        );
        assert_eq!(
            configured.backdrop.focus.border,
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
            configured.backdrop.drag_target,
            LayoutConfig::default().backdrop.drag_target
        );
        assert_eq!(
            configured.backdrop.split_resize,
            LayoutConfig::default().backdrop.split_resize
        );
        assert_eq!(
            parse_source(
                r#"backdrop = { splitResize = { background = "none" } }"#,
                "config.lua"
            )
            .unwrap()
            .backdrop
            .split_resize
            .background,
            BackdropColor::None
        );

        let partial = parse_source(
            r##"backdrop = { focus = { border = "#FF3B30" } }"##,
            "config.lua",
        )
        .unwrap();
        assert_eq!(
            partial.backdrop.focus.border,
            BackdropColor::Rgba(255, 59, 48, 255)
        );
        assert_eq!(partial.backdrop.focus.background, BackdropColor::None);
        assert_eq!(
            parse_source(
                r##"backdrop = { focus = { border = "none" } }"##,
                "config.lua"
            )
            .unwrap()
            .backdrop
            .focus
            .border,
            BackdropColor::None
        );
    }

    #[test]
    fn standin_controls_default_on_and_accept_each_switch() {
        let default = parse_source("", "config.lua").unwrap().standin_controls;
        assert_eq!(
            default,
            spool_domain::StandInControlsConfig {
                enabled: true,
                blur: true,
            }
        );

        let configured = parse_source(
            "standinControls = { enabled = false, blur = false }",
            "config.lua",
        )
        .unwrap()
        .standin_controls;
        assert_eq!(
            configured,
            spool_domain::StandInControlsConfig {
                enabled: false,
                blur: false,
            }
        );

        let partial = parse_source("standinControls = { blur = false }", "config.lua")
            .unwrap()
            .standin_controls;
        assert_eq!(
            partial,
            spool_domain::StandInControlsConfig {
                enabled: true,
                blur: false,
            }
        );
    }

    #[test]
    fn invalid_standin_control_values_reject_the_whole_config() {
        for source in [
            "standinControls = true",
            "standinControls = { enabled = \"yes\" }",
            "standinControls = { blur = 1 }",
            "standinControls = { unknown = true }",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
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
            "backdrop = { focus = true }",
            "backdrop = { focus = { border = 1 } }",
            "backdrop = { focus = { border = \"red\" } }",
            "backdrop = { focus = { border = \"#12345\" } }",
            "backdrop = { focus = { border = \"#GGGGGG\" } }",
            "backdrop = { focus = { glow = \"white\" } }",
            "backdrop = { unknown = 1 }",
            "backdrop = { enabled = \"yes\" }",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(error.to_string().contains("backdrop"), "{source}: {error}");
        }
    }

    #[test]
    fn loop_hz_defaults_to_60_and_only_accepts_integers_from_1_through_120() {
        assert_eq!(parse_source("", "config.lua").unwrap().loop_hz, 60);
        assert_eq!(parse_source("loopHz = 1", "config.lua").unwrap().loop_hz, 1);
        assert_eq!(
            parse_source("loopHz = 30", "config.lua").unwrap().loop_hz,
            30
        );
        assert_eq!(
            parse_source("loopHz = 120", "config.lua").unwrap().loop_hz,
            120
        );
        for source in [
            "loopHz = 0",
            "loopHz = -1",
            "loopHz = 121",
            "loopHz = 30.5",
            "loopHz = '60'",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(error.to_string().contains("loopHz"), "{source}: {error}");
        }
    }

    #[test]
    fn floating_move_step_defaults_to_24_and_requires_a_finite_positive_number() {
        assert_eq!(
            parse_source("", "config.lua").unwrap().floating_move_step,
            24.0
        );
        assert_eq!(
            parse_source("floatingMoveStep = 13.5", "config.lua")
                .unwrap()
                .floating_move_step,
            13.5
        );
        for source in [
            "floatingMoveStep = 0",
            "floatingMoveStep = -1",
            "floatingMoveStep = 1 / 0",
            "floatingMoveStep = 0 / 0",
            "floatingMoveStep = '24'",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(
                error.to_string().contains("floatingMoveStep"),
                "{source}: {error}"
            );
        }
    }

    #[test]
    fn ratio_presets_default_to_the_symmetric_list_and_require_ascending_bounded_values() {
        let defaults = LayoutConfig::default();
        assert_eq!(
            parse_source("", "config.lua").unwrap().ratio_presets,
            defaults.ratio_presets
        );
        assert_eq!(
            parse_source("ratioPresets = { 0.25, 0.5, 0.75 }", "config.lua")
                .unwrap()
                .ratio_presets,
            vec![0.25, 0.5, 0.75]
        );
        assert_eq!(
            parse_source("ratioPresets = { 1/3 }", "config.lua")
                .unwrap()
                .ratio_presets,
            vec![1.0 / 3.0]
        );
        for source in [
            "ratioPresets = {}",
            "ratioPresets = { 0.5, 0.4 }",
            "ratioPresets = { 0.2, 0.2 }",
            "ratioPresets = { 0.09, 0.5 }",
            "ratioPresets = { 0.5, 0.91 }",
            "ratioPresets = { 0.2, 1 / 0 }",
            "ratioPresets = { 0.2, 0 / 0 }",
            "ratioPresets = { 0.2, '0.5' }",
            "ratioPresets = 0.5",
            "ratioPresets = { low = 0.2 }",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(
                error.to_string().contains("ratioPresets"),
                "{source}: {error}"
            );
        }
    }

    #[test]
    fn ratio_step_defaults_to_five_percent_and_stays_between_zero_and_one() {
        assert_eq!(parse_source("", "config.lua").unwrap().ratio_step, 0.05);
        assert_eq!(
            parse_source("ratioStep = 0.1", "config.lua")
                .unwrap()
                .ratio_step,
            0.1
        );
        for source in [
            "ratioStep = 0",
            "ratioStep = -0.05",
            "ratioStep = 1",
            "ratioStep = 1.5",
            "ratioStep = 1 / 0",
            "ratioStep = 0 / 0",
            "ratioStep = '0.05'",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(error.to_string().contains("ratioStep"), "{source}: {error}");
        }
    }

    #[test]
    fn partial_values_keep_built_in_defaults() {
        let config = parse_source(
            "spacePadding = { top = 4 }\ncontainerPadding = 10",
            "config.lua",
        )
        .unwrap();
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

    #[test]
    fn window_frame_animation_defaults_on_and_accepts_both_booleans() {
        assert!(
            parse_source("", "config.lua")
                .unwrap()
                .window_frame_animation
        );
        for source in [
            "windowFrameAnimation = false",
            "windowFrameAnimation = true",
        ] {
            let config = parse_source(source, "config.lua").unwrap_or_else(|error| {
                panic!("{source}: {error}");
            });
            assert_eq!(
                config.window_frame_animation,
                source.ends_with("true"),
                "{source}"
            );
        }
    }

    #[test]
    fn invalid_window_frame_animation_rejects_the_whole_chunk() {
        let error = parse_source(
            "windowFrameAnimation = 'false'\ncontainerPadding = 12\n",
            "config.lua",
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("windowFrameAnimation"),
            "{error}"
        );
        assert!(
            parse_source("containerPadding = 12", "config.lua")
                .unwrap()
                .container_padding
                == 12.0
        );
    }

    #[test]
    fn space_switch_animation_and_duration_accept_boundary_values() {
        for (mode, duration) in [("system", 0), ("stretch", 1000), ("instant", 250)] {
            let source =
                format!("spaceSwitchAnimation = '{mode}'\nspaceStretchDurationMs = {duration}\n");
            let config = parse_source(&source, "config.lua").unwrap_or_else(|error| {
                panic!("{source}: {error}");
            });
            assert_eq!(config.space_switch_animation.as_str(), mode);
            assert_eq!(config.space_stretch_duration_ms, duration);
        }
    }

    #[test]
    fn invalid_space_switch_values_reject_the_whole_chunk_with_field_and_position() {
        for (source, path, message) in [
            (
                "spaceSwitchAnimation = 'animated'\ncontainerPadding = 12\n",
                "spaceSwitchAnimation",
                "expected one of system, stretch, instant, found \"animated\"",
            ),
            (
                "spaceStretchDurationMs = 1.5\ncontainerPadding = 12\n",
                "spaceStretchDurationMs",
                "expected a whole number, found 1.5",
            ),
            (
                "spaceStretchDurationMs = -1\ncontainerPadding = 12\n",
                "spaceStretchDurationMs",
                "expected an integer from 0 through 1000, found -1",
            ),
            (
                "spaceStretchDurationMs = 1001\ncontainerPadding = 12\n",
                "spaceStretchDurationMs",
                "expected an integer from 0 through 1000, found 1001",
            ),
        ] {
            let error = parse_source(source, "config.lua").unwrap_err().to_string();
            assert!(error.starts_with("config.lua:"), "{source}: {error}");
            assert!(error.contains(path), "{source}: {error}");
            assert!(error.contains(message), "{source}: {error}");
        }
    }

    #[test]
    fn container_padding_accepts_zero_and_rejects_invalid_numbers() {
        assert_eq!(
            parse_source("containerPadding = 0", "config.lua")
                .unwrap()
                .container_padding,
            0.0
        );
        for source in [
            "containerPadding = -1",
            "containerPadding = 1 / 0",
            "containerPadding = 0 / 0",
            "containerPadding = '6'",
        ] {
            let error = parse_source(source, "config.lua").unwrap_err();
            assert!(
                error.to_string().contains("containerPadding"),
                "{source}: {error}"
            );
        }
    }

    #[test]
    fn legacy_padding_gap_and_backdrop_spread_are_ignored() {
        let config = parse_source(
            "padding = { top = 20, bottom = 20, left = 20, right = 20 }\n\
             gap = 40\nbackdropSpread = 9",
            "config.lua",
        )
        .unwrap();
        assert_eq!(config.space_padding, LayoutPadding::default());
        assert_eq!(config.container_padding, 6.0);
        assert!(config.key_bindings.is_empty());
    }

    #[test]
    fn empty_comment_only_and_unknown_globals_keep_defaults() {
        for source in [
            "",
            "-- nothing here\n\n",
            "futureField = 1\nother = { nested = true }",
        ] {
            let config = parse_source(source, "config.lua").unwrap();
            assert_eq!(config.container_padding, 6.0);
            assert_eq!(config.space_padding, LayoutPadding::default());
            assert!(config.key_bindings.is_empty());
        }
    }

    #[test]
    fn focus_wrapping_accepts_i3_spellings_and_booleans() {
        assert_eq!(
            parse_source("focusWrapping = 'yes'", "config.lua")
                .unwrap()
                .focus_wrapping,
            FocusWrapping::On
        );
        assert_eq!(
            parse_source("focusWrapping = false", "config.lua")
                .unwrap()
                .focus_wrapping,
            FocusWrapping::Off
        );
        assert_eq!(
            parse_source("focusWrapping = 'workspace'", "config.lua")
                .unwrap()
                .focus_wrapping,
            FocusWrapping::Workspace
        );
    }

    #[test]
    fn simple_lua_actions_parse_into_typed_hotkey_commands() {
        let bindings =
            parse_bindings(r#"keys = { { chord = "cmd+alt+h", action = "focusLeft" } }"#).unwrap();
        assert_eq!(
            bindings[0].command,
            spool_domain::HotkeyCommand::Focus(spool_domain::FocusCommand::Left)
        );
    }

    #[test]
    fn keys_table_preserves_order_and_disallows_duplicate_normalized_chords() {
        let bindings = parse_bindings(
            r#"
            keys = {
              { chord = "cmd+alt+h", action = "focusLeft" },
              { chord = "ctrl+shift+left", action = "focusUp" },
            }
            "#,
        )
        .unwrap();
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].chord.key_code, 4);
        assert_eq!(
            bindings[0].chord.modifiers,
            KeyModifiers::COMMAND | KeyModifiers::OPTION
        );
        assert_eq!(bindings[1].chord.to_string(), "ctrl+shift+left");

        let duplicate = parse_source(
            r#"
            keys = {
              { chord = "cmd+alt+h", action = "focusLeft" },
              { chord = "option+command+h", action = "focusRight" },
            }
            "#,
            "config.lua",
        )
        .unwrap_err();
        assert!(
            duplicate.to_string().contains("keys[2].chord"),
            "{duplicate}"
        );
        assert!(duplicate.to_string().contains("keys[1]"), "{duplicate}");
    }

    #[test]
    fn parameterized_container_actions_keep_id_direction_and_follow_distinct() {
        let bindings = parse_bindings(
            r#"
            keys = {
              { chord = "alt+1", action = "switchSpace", spaceId = "368" },
              { chord = "alt+2", action = "moveContainerToSpace", direction = "next", follow = true },
              { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left" },
              { chord = "ctrl+alt+shift+l", action = "moveContainerToDisplay", displayId = "display-uuid" },
              { chord = "alt+shift+h", action = "swap", direction = "left" },
              { chord = "alt+shift+j", action = "swap", direction = "down" },
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            bindings[0].command,
            HotkeyCommand::SwitchSpace(SpaceTarget::Id(SpaceId(368)))
        );
        assert_eq!(
            bindings[1].command,
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Step(SpaceStep::Next),
                follow: true,
            }
        );
        assert_eq!(
            bindings[2].command,
            HotkeyCommand::FocusDisplay(DisplayTarget::Direction(FocusDirection::Left))
        );
        assert_eq!(
            bindings[3].command,
            HotkeyCommand::MoveContainerToDisplay {
                target: DisplayTarget::Id(DisplayId("display-uuid".into())),
                follow: false,
            }
        );
        assert_eq!(
            bindings[4].command,
            HotkeyCommand::Swap(FocusDirection::Left)
        );
        assert_eq!(
            bindings[5].command,
            HotkeyCommand::Swap(FocusDirection::Down)
        );
    }

    #[test]
    fn space_index_bindings_accept_a_positive_integer_and_reject_mixing_or_zero() {
        let bindings = parse_bindings(
            r#"
            keys = {
              { chord = "alt+2", action = "switchSpace", index = 2 },
              { chord = "alt+shift+3", action = "moveContainerToSpace", index = 3, follow = true },
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            bindings[0].command,
            HotkeyCommand::SwitchSpace(SpaceTarget::Index(2))
        );
        assert_eq!(
            bindings[1].command,
            HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Index(3),
                follow: true,
            }
        );

        for source in [
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = 0 } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = -1 } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = 2.5 } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = "2" } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = true } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = 2, spaceId = "368" } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", index = 2, direction = "next" } }"#,
            r#"keys = { { chord = "alt+1", action = "focusLeft", index = 2 } }"#,
            r#"keys = { { chord = "ctrl+alt+h", action = "focusDisplay", direction = "left", index = 2 } }"#,
        ] {
            assert!(parse_bindings(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn parameterized_actions_reject_mixed_ids_directions_and_unexpected_fields() {
        for source in [
            r#"keys = { { chord = "alt+1", action = "switchSpace", direction = "next", spaceId = "368" } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", direction = "right" } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace" } }"#,
            r#"keys = { { chord = "alt+1", action = "focusDisplay", direction = "left", displayId = "x" } }"#,
            r#"keys = { { chord = "alt+1", action = "moveContainerToSpace", spaceId = "368", follow = "yes" } }"#,
            r#"keys = { { chord = "alt+1", action = "focusLeft", direction = "left" } }"#,
            r#"keys = { { chord = "alt+1", action = "swap" } }"#,
            r#"keys = { { chord = "alt+1", action = "swapWindow" } }"#,
            r#"keys = { { chord = "alt+1", action = "switchSpace", direction = "next", typo = "x" } }"#,
        ] {
            assert!(parse_bindings(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn empty_or_absent_keys_mean_no_hotkeys() {
        assert!(
            parse_source("keys = {}", "config.lua")
                .unwrap()
                .key_bindings
                .is_empty()
        );
        assert!(
            parse_source("keys = nil", "config.lua")
                .unwrap()
                .key_bindings
                .is_empty()
        );
        assert!(
            parse_source("", "config.lua")
                .unwrap()
                .key_bindings
                .is_empty()
        );
    }

    #[test]
    fn any_invalid_field_or_binding_rejects_the_whole_chunk() {
        for source in [
            "spacePadding = 12",
            "containerPadding = -1",
            "offscreenCorner = 'nowhere'",
            "focusWrapping = 'sometimes'",
            "floatingMoveStep = 0",
            "snapshotRefreshIntervalMs = 1.5",
            "keys = { { chord = 'cmd+nosuchkey', action = 'reconcile' } }",
            "keys = { { chord = 'cmd+alt+h', action = 'retile' } }",
            "keys = { { chord = 'cmd+alt+h' } }",
            "keys = { { action = 'reconcile' } }",
            "keys = { reconcile = 'cmd+alt+r' }",
            "keys = { 1 }",
        ] {
            assert!(
                parse_source(source, "config.lua").is_err(),
                "accepted {source}"
            );
        }
    }

    #[test]
    fn a_leftover_icon_only_threshold_is_ignored_without_reverting_the_config() {
        let config = parse_source(
            "containerPadding = 8\nsnapshotRefreshIntervalMs = 250\n\
             iconOnlyThreshold = { width = 200 }",
            "config.lua",
        )
        .expect("an unknown top-level global must not reject the chunk");

        assert_eq!(config.container_padding, 8.0);
        assert_eq!(config.snapshot_refresh_interval_ms, 250);
        assert_ne!(
            config.container_padding,
            LayoutConfig::default().container_padding
        );
    }

    #[test]
    fn load_from_source_falls_back_to_the_bundled_chunk_then_built_in_defaults() {
        let bundled = "containerPadding = 37\nfloatingMoveStep = 31\nkeys = { { chord = 'cmd+alt+r', action = 'reconcile' } }";
        let config = load_from_source(
            "containerPadding = -1\nfloatingMoveStep = 0\nwindowCornerRadius = 'round'",
            Some(bundled),
        );
        assert_eq!(config.container_padding, 37.0);
        assert_eq!(config.floating_move_step, 31.0);
        assert_eq!(config.key_bindings[0].command, HotkeyCommand::Reconcile);

        let final_fallback = load_from_source("gap = )", None);
        assert_eq!(final_fallback.container_padding, 6.0);
        assert_eq!(final_fallback.key_bindings.len(), 0);
    }

    #[test]
    fn json_and_lua_documents_are_field_for_field_equal() {
        let json = r##"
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
  "backdrop": { "enabled": false, "focus": { "background": "#11223344", "border": "accent" } },
  "standinControls": { "enabled": false, "blur": true },
  "ratioPresets": [0.2, 0.3333333333333333, 0.5, 0.8],
  "ratioStep": 0.1,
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
        let lua = r##"
schemaVersion = 1
spacePadding = { top = 4, bottom = 6, left = 8, right = 10 }
containerPadding = 12.5
loopHz = 30
floatingMoveStep = 13
offscreenCorner = "left"
snapshotRefreshIntervalMs = 250
minContainerSize = { width = 100, height = 120 }
windowCornerRadius = 8
focusWrapping = "workspace"
backdrop = { enabled = false, focus = { background = "#11223344", border = "accent" } }
standinControls = { enabled = false, blur = true }
ratioPresets = { 0.2, 1/3, 0.5, 0.8 }
ratioStep = 0.1
keys = {
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+1", action = "switchSpace", index = 2 },
}
windowRules = {
  enabled = false,
  adoptExisting = true,
  rules = {
    { name = "finder-floats", match = { appName = "Finder", titleRegex = " - Finder$" }, action = { floating = true } },
    { match = { bundleId = "com.apple.systempreferences" }, action = { ignore = true } },
  },
}
"##;
        let from_json = load_document(json, ConfigFormat::Json, "config.json").unwrap();
        let from_lua = load_document(lua, ConfigFormat::Lua, "config.lua").unwrap();
        assert_eq!(from_json, from_lua);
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
        let error = load_document(
            "{\n  \"schemaVersion\": 2\n}\n",
            ConfigFormat::Json,
            "config.json",
        )
        .unwrap_err()
        .to_string();
        assert!(error.starts_with("config.json:2:"), "{error}");
        assert!(error.contains("schemaVersion"), "{error}");
        assert!(error.contains("not supported"), "{error}");
    }

    #[test]
    fn json_errors_carry_line_column_and_field_path() {
        let cases = [
            (
                "{\n  \"containerPadding\": \"wide\"\n}\n",
                "config.json:2:",
                "containerPadding",
            ),
            (
                "{\"keys\": [{\"chord\": \"alt+r\", \"action\": \"reconcile\", \"typo\": 1}]}",
                "config.json:1:",
                "keys[1].typo",
            ),
            (
                "{\"windowRules\": {\"enabled\": true, \"typo\": 1}}",
                "config.json:1:",
                "windowRules.typo",
            ),
            (
                "{\"windowRules\": {\"rules\": [{\"match\": {}}]}}",
                "config.json:1:",
                "windowRules.rules[1]",
            ),
        ];
        for (source, position, path) in cases {
            let error = load_document(source, ConfigFormat::Json, "config.json")
                .unwrap_err()
                .to_string();
            assert!(error.starts_with(position), "{source}: {error}");
            assert!(error.contains(path), "{source}: {error}");
        }

        let syntax = load_document("{\"a\": }\n", ConfigFormat::Json, "config.json")
            .unwrap_err()
            .to_string();
        assert!(syntax.starts_with("config.json:1:"), "{syntax}");
    }

    #[test]
    fn lua_evaluation_errors_keep_the_config_line() {
        let error = load_document("containerPadding = )", ConfigFormat::Lua, "config.lua")
            .unwrap_err()
            .to_string();
        assert!(error.contains("config.lua:1"), "{error}");
    }

    #[test]
    fn lua_non_plain_data_is_rejected_with_a_field_path() {
        let error = parse_source(
            "windowRules = { rules = { { match = { title = function() end } } } }",
            "config.lua",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("windowRules.rules[1].match.title"),
            "{error}"
        );
        assert!(error.contains("not plain data"), "{error}");

        let mixed = parse_source(
            "keys = { { chord = 'alt+r', action = 'reconcile' }, extra = 1 }",
            "config.lua",
        )
        .unwrap_err()
        .to_string();
        assert!(mixed.contains("keys"), "{mixed}");
        assert!(
            mixed.contains("mixes array indices and named fields"),
            "{mixed}"
        );

        let non_string_key = parse_source("keys = { [true] = 1 }", "config.lua")
            .unwrap_err()
            .to_string();
        assert!(non_string_key.contains("keys"), "{non_string_key}");
        assert!(
            non_string_key.contains("table keys must be strings"),
            "{non_string_key}"
        );
    }

    #[test]
    fn unknown_top_level_fields_are_ignored_but_rule_subtrees_reject_them() {
        let config = parse_source(
            "futureField = { nested = true }\ncontainerPadding = 9",
            "config.lua",
        )
        .unwrap();
        assert_eq!(config.container_padding, 9.0);

        for (source, path) in [
            (
                "keys = { { chord = 'alt+r', action = 'reconcile', typo = 1 } }",
                "keys[1].typo",
            ),
            ("windowRules = { typo = 1 }", "windowRules.typo"),
        ] {
            let error = parse_source(source, "config.lua").unwrap_err().to_string();
            assert!(error.contains(path), "{source}: {error}");
        }
    }

    #[test]
    fn a_lua_chunk_may_return_the_document_table() {
        let document = load_document(
            "return { containerPadding = 11, windowRules = { enabled = false } }",
            ConfigFormat::Lua,
            "config.lua",
        )
        .unwrap();
        assert_eq!(document.layout.container_padding, 11.0);
        assert!(!document.rule_set.enabled);

        let ignored_unknown = load_document(
            "return { containerPadding = 12, future = function() end }",
            ConfigFormat::Lua,
            "config.lua",
        )
        .unwrap();
        assert_eq!(ignored_unknown.layout.container_padding, 12.0);
    }

    fn slot(value: usize) -> std::num::NonZeroUsize {
        std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
    }

    #[test]
    fn window_rules_accept_an_empty_list_and_default_their_switches() {
        let defaults = parse_source("", "config.lua").unwrap();
        assert_eq!(defaults.container_padding, 6.0);
        assert!(RuleSet::default().enabled);
        assert!(!RuleSet::default().adopt_existing);

        for source in [
            "windowRules = {}",
            "windowRules = { rules = {} }",
            "windowRules = { enabled = false, adoptExisting = true }",
        ] {
            parse_source(source, "config.lua").unwrap_or_else(|error| panic!("{source}: {error}"));
        }

        let disabled = load_document(
            "windowRules = { enabled = false, adoptExisting = true }",
            ConfigFormat::Lua,
            "config.lua",
        )
        .unwrap();
        assert_eq!(
            disabled.rule_set,
            RuleSet {
                enabled: false,
                adopt_existing: true,
                rules: Vec::new(),
            }
        );
    }

    #[test]
    fn window_rules_parse_in_order_with_compiled_regexes_and_names() {
        let document = load_document(
            r##"
windowRules = {
  rules = {
    { name = "finder-floats", match = { appName = "Finder", titleRegex = " - Finder$" }, action = { floating = true } },
    { match = { bundleId = "com.apple.systempreferences" }, action = { ignore = true } },
  },
}
"##,
            ConfigFormat::Lua,
            "config.lua",
        )
        .unwrap();
        let rules = &document.rule_set.rules;
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].name.as_deref(), Some("finder-floats"));
        assert_eq!(rules[0].matches.app_name.as_deref(), Some("Finder"));
        assert_eq!(
            rules[0]
                .matches
                .title_regex
                .as_ref()
                .map(spool_domain::TitlePattern::as_str),
            Some(" - Finder$")
        );
        assert_eq!(rules[0].action, spool_domain::RuleAction::Floating);
        assert_eq!(rules[1].name, None);
        assert_eq!(rules[1].action, spool_domain::RuleAction::Ignore);
    }

    #[test]
    fn window_rule_space_and_slot_actions_parse_their_one_based_targets() {
        let document = load_document(
            r#"
windowRules = {
  rules = {
    { name = "browser-to-desk", match = { appName = "Safari" }, action = { space = { id = "3987" } } },
    { name = "chat-to-second", match = { appName = "Slack" }, action = { space = { index = 2 }, follow = true } },
    { name = "editor-first", match = { appName = "Code" }, action = { slot = 1 } },
    { name = "terminal-desk-two", match = { appName = "Terminal" }, action = { space = { index = 2 }, slot = 1 } },
    { name = "panel-floats-there", match = { appName = "Panel" }, action = { floating = true, space = { id = "7" } } },
  },
}
"#,
            ConfigFormat::Lua,
            "config.lua",
        )
        .unwrap();
        let rules = &document.rule_set.rules;
        assert_eq!(rules.len(), 5);
        assert_eq!(
            rules[0].action,
            spool_domain::RuleAction::Space {
                target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(3987)),
                follow: false,
                floating: false,
            }
        );
        assert_eq!(
            rules[1].action,
            spool_domain::RuleAction::Space {
                target: spool_domain::RuleSpaceTarget::Index(2),
                follow: true,
                floating: false,
            }
        );
        assert_eq!(
            rules[2].action,
            spool_domain::RuleAction::Slot { index: slot(1) }
        );
        assert_eq!(
            rules[3].action,
            spool_domain::RuleAction::SpaceAtSlot {
                target: spool_domain::RuleSpaceTarget::Index(2),
                slot: slot(1),
                follow: false,
            }
        );
        assert_eq!(
            rules[4].action,
            spool_domain::RuleAction::Space {
                target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(7)),
                follow: false,
                floating: true,
            }
        );

        // The JSON front-end accepts the integer form of `id` too.
        let document = load_document(
            r#"{"windowRules":{"rules":[{"match":{"appName":"Safari"},"action":{"space":{"id":3987},"slot":2}}]}}"#,
            ConfigFormat::Json,
            "config.json",
        )
        .unwrap();
        assert_eq!(
            document.rule_set.rules[0].action,
            spool_domain::RuleAction::SpaceAtSlot {
                target: spool_domain::RuleSpaceTarget::Id(spool_domain::SpaceId(3987)),
                slot: slot(2),
                follow: false,
            }
        );
    }

    #[test]
    fn window_rule_syntax_errors_reject_the_whole_document_with_a_path() {
        let cases = [
            (
                r#"windowRules = { rules = { { match = { typo = "x" }, action = { floating = true } } } }"#,
                "windowRules.rules[1].match.typo",
                "unknown field",
            ),
            (
                r#"windowRules = { rules = { { match = {}, action = { floating = true } } } }"#,
                "windowRules.rules[1].match",
                "at least one match key",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = {} } } }"#,
                "windowRules.rules[1].action",
                "at least one of space, slot, floating, or ignore",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { floating = false } } } }"#,
                "windowRules.rules[1].action.floating",
                "must be true",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { ignore = true, floating = true } } } }"#,
                "windowRules.rules[1].action",
                "ignore is exclusive",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { ignore = true, space = { index = 2 } } } } }"#,
                "windowRules.rules[1].action",
                "ignore is exclusive",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { space = {} } } } }"#,
                "windowRules.rules[1].action.space",
                "exactly one of id or index",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { space = { id = "1", index = 2 } } } } }"#,
                "windowRules.rules[1].action.space",
                "mutually exclusive",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { space = { index = 0 } } } } }"#,
                "windowRules.rules[1].action.space.index",
                "1-based index",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { space = { id = "desk" } } } } }"#,
                "windowRules.rules[1].action.space.id",
                "numeric Space id",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { space = { id = 1, typo = 2 } } } } }"#,
                "windowRules.rules[1].action.space.typo",
                "unknown field",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { slot = 0 } } } }"#,
                "windowRules.rules[1].action.slot",
                "1-based index",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { floating = true, slot = 1 } } } }"#,
                "windowRules.rules[1].action",
                "slot cannot be combined with floating",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { follow = true } } } }"#,
                "windowRules.rules[1].action",
                "follow requires space",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { slot = 1, follow = false } } } }"#,
                "windowRules.rules[1].action",
                "follow requires space",
            ),
            (
                r#"windowRules = { rules = { { name = "dup", match = { appName = "a" }, action = { ignore = true } }, { name = "dup", match = { appName = "b" }, action = { floating = true } } } }"#,
                "windowRules.rules[2].name",
                "must be unique",
            ),
            (
                r#"windowRules = { rules = { { match = { titleRegex = "([unclosed" }, action = { floating = true } } } }"#,
                "windowRules.rules[1].match.titleRegex",
                "invalid titleRegex",
            ),
            (
                r#"windowRules = { rules = { { match = { appName = "x" }, action = { floating = true }, typo = 1 } } }"#,
                "windowRules.rules[1].typo",
                "unknown field",
            ),
        ];
        for (source, path, message) in cases {
            let error = parse_source(source, "config.lua").unwrap_err().to_string();
            assert!(error.contains(path), "{path}: {error}");
            assert!(error.contains(message), "{path}: {error}");
        }
    }

    #[test]
    fn a_rule_function_rejects_the_whole_document() {
        let error = parse_source(
            r##"
windowRules = {
  rules = {
    { match = { title = function(window) return true end }, action = { floating = true } },
  },
}
"##,
            "config.lua",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("windowRules.rules[1].match.title"),
            "{error}"
        );
        assert!(error.contains("not plain data"), "{error}");
    }

    #[test]
    fn invalid_rules_fall_back_to_bundled_defaults_as_a_whole() {
        let source = r#"windowRules = { rules = { { match = { titleRegex = "(" }, action = { floating = true } } } }"#;
        let config = load_from_source(source, Some(crate::bundled_default()));
        assert!(config.key_bindings.len() > 1);
        assert_eq!(config.container_padding, 6.0);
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
  "backdrop": { "enabled": false, "focus": { "background": "#11223344", "border": "accent" } },
  "standinControls": { "enabled": false, "blur": true },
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

    const PARITY_TOML: &str = r##"
schemaVersion = 1
spacePadding = { top = 4, bottom = 6, left = 8, right = 10 }
containerPadding = 12.5
loopHz = 30
floatingMoveStep = 13
offscreenCorner = "left"
snapshotRefreshIntervalMs = 250
minContainerSize = { width = 100, height = 120 }
windowCornerRadius = 8
focusWrapping = "workspace"
backdrop = { enabled = false, focus = { background = "#11223344", border = "accent" } }
standinControls = { enabled = false, blur = true }
ratioPresets = [0.2, 0.3333333333333333, 0.5, 0.8]
ratioStep = 0.1
spaceSwitchAnimation = "stretch"
spaceStretchDurationMs = 120
keys = [
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+1", action = "switchSpace", index = 2 },
]
[windowRules]
enabled = false
adoptExisting = true

[[windowRules.rules]]
name = "finder-floats"
match = { appName = "Finder", titleRegex = " - Finder$" }
action = { floating = true }

[[windowRules.rules]]
match = { bundleId = "com.apple.systempreferences" }
action = { ignore = true }
"##;

    const PARITY_YAML: &str = r##"
schemaVersion: 1
spacePadding: { top: 4, bottom: 6, left: 8, right: 10 }
containerPadding: 12.5
loopHz: 30
floatingMoveStep: 13
offscreenCorner: left
snapshotRefreshIntervalMs: 250
minContainerSize: { width: 100, height: 120 }
windowCornerRadius: 8
focusWrapping: workspace
backdrop:
  enabled: false
  focus: { background: "#11223344", border: accent }
standinControls: { enabled: false, blur: true }
ratioPresets: [0.2, 0.3333333333333333, 0.5, 0.8]
ratioStep: 0.1
spaceSwitchAnimation: stretch
spaceStretchDurationMs: 120
keys:
  - { chord: alt+r, action: reconcile }
  - { chord: alt+1, action: switchSpace, index: 2 }
windowRules:
  enabled: false
  adoptExisting: true
  rules:
    - name: finder-floats
      match: { appName: Finder, titleRegex: " - Finder$" }
      action: { floating: true }
    - match: { bundleId: com.apple.systempreferences }
      action: { ignore: true }
"##;

    const PARITY_LUA: &str = r##"
schemaVersion = 1
spacePadding = { top = 4, bottom = 6, left = 8, right = 10 }
containerPadding = 12.5
loopHz = 30
floatingMoveStep = 13
offscreenCorner = "left"
snapshotRefreshIntervalMs = 250
minContainerSize = { width = 100, height = 120 }
windowCornerRadius = 8
focusWrapping = "workspace"
backdrop = { enabled = false, focus = { background = "#11223344", border = "accent" } }
standinControls = { enabled = false, blur = true }
ratioPresets = { 0.2, 1/3, 0.5, 0.8 }
ratioStep = 0.1
spaceSwitchAnimation = "stretch"
spaceStretchDurationMs = 120
keys = {
  { chord = "alt+r", action = "reconcile" },
  { chord = "alt+1", action = "switchSpace", index = 2 },
}
windowRules = {
  enabled = false,
  adoptExisting = true,
  rules = {
    { name = "finder-floats", match = { appName = "Finder", titleRegex = " - Finder$" }, action = { floating = true } },
    { match = { bundleId = "com.apple.systempreferences" }, action = { ignore = true } },
  },
}
"##;

    #[test]
    fn json_toml_yaml_and_lua_produce_the_same_config_value_tree() {
        let expected_value = load_value(PARITY_JSON, ConfigFormat::Json, "config.json")
            .unwrap()
            .canonical_form();
        for (format, source) in [
            (ConfigFormat::Json, PARITY_JSON),
            (ConfigFormat::Toml, PARITY_TOML),
            (ConfigFormat::Yaml, PARITY_YAML),
            (ConfigFormat::Lua, PARITY_LUA),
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
    fn json_toml_yaml_and_lua_documents_are_field_for_field_equal() {
        let expected = load_document(PARITY_JSON, ConfigFormat::Json, "config.json").unwrap();
        for (format, source) in [
            (ConfigFormat::Json, PARITY_JSON),
            (ConfigFormat::Toml, PARITY_TOML),
            (ConfigFormat::Yaml, PARITY_YAML),
            (ConfigFormat::Lua, PARITY_LUA),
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
            spool_domain::RuleAction::Floating
        );
        assert_eq!(
            expected.rule_set.rules[0]
                .matches
                .title_regex
                .as_ref()
                .map(spool_domain::TitlePattern::as_str),
            Some(" - Finder$")
        );
        assert_eq!(
            expected.rule_set.rules[1].action,
            spool_domain::RuleAction::Ignore
        );
        assert_eq!(expected.layout.key_bindings.len(), 2);
        assert_eq!(expected.layout.space_switch_animation.as_str(), "stretch");
        assert_eq!(expected.layout.space_stretch_duration_ms, 120);
    }

    #[test]
    fn invalid_space_switch_values_reject_each_format_and_fall_back_to_the_bundled_default() {
        for (format, prefix, bad_mode, bad_duration) in [
            (
                ConfigFormat::Json,
                "{\"containerPadding\": 12, ",
                "\"animated\"",
                "1001",
            ),
            (
                ConfigFormat::Toml,
                "containerPadding = 12\n",
                "\"animated\"",
                "1001",
            ),
            (
                ConfigFormat::Yaml,
                "containerPadding: 12\n",
                "animated",
                "1001",
            ),
            (
                ConfigFormat::Lua,
                "containerPadding = 12\n",
                "'animated'",
                "1001",
            ),
        ] {
            for (key, value, path, message) in [
                (
                    "spaceSwitchAnimation",
                    bad_mode,
                    "spaceSwitchAnimation",
                    "expected one of system, stretch, instant, found \"animated\"",
                ),
                (
                    "spaceStretchDurationMs",
                    bad_duration,
                    "spaceStretchDurationMs",
                    "expected an integer from 0 through 1000, found 1001",
                ),
            ] {
                let source = match format {
                    ConfigFormat::Json => format!("{prefix}\"{key}\": {value}}}"),
                    ConfigFormat::Yaml => format!("{prefix}{key}: {value}\n"),
                    _ => format!("{prefix}{key} = {value}\n"),
                };
                let error = load_document(&source, format, "config")
                    .unwrap_err()
                    .to_string();
                assert!(error.contains(path), "{source}: {error}");
                assert!(error.contains(message), "{source}: {error}");

                // The real startup seam falls back to the whole bundled
                // document, not to a document with just this field defaulted.
                let directory = std::env::temp_dir().join(format!(
                    "spool-animation-fallback-{}-{}-{path}",
                    std::process::id(),
                    format.as_str()
                ));
                std::fs::create_dir_all(&directory).unwrap();
                let file = directory.join(format!("config.{}", format.as_str()));
                std::fs::write(&file, &source).unwrap();
                let config = crate::load_startup_document(&file).layout;
                std::fs::remove_dir_all(&directory).unwrap();
                assert_eq!(config.container_padding, 6.0, "{source}");
                assert_eq!(config.space_switch_animation.as_str(), "system", "{source}");
                assert_eq!(config.space_stretch_duration_ms, 250, "{source}");
            }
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
            (ConfigFormat::Toml, "spaceSwitchAnimaton = 'instant'\n"),
            (ConfigFormat::Yaml, "spaceSwitchAnimaton: instant\n"),
            (ConfigFormat::Lua, "spaceSwitchAnimaton = 'instant'\n"),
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
            (
                "[windowRules]\ntypo = 1\n",
                "config.toml:2:",
                "windowRules.typo",
            ),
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
                "windowRules:\n  typo: 1\n",
                "config.yaml:2:",
                "windowRules.typo",
            ),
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
}
