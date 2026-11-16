use crate::ConfigError;
use crate::lua::LuaRuntime;
use mlua::{Table, Value};
use spool_domain::{
    FocusWrapping, HotkeyAction, KeyBinding, KeyChord, LayoutConfig, LayoutPadding,
    OffscreenCorner, Size,
};
use std::collections::HashMap;

pub fn parse_source(source: &str, chunk_name: &str) -> Result<LayoutConfig, ConfigError> {
    let mut runtime = LuaRuntime::new()?;
    runtime.evaluate(source, chunk_name)?;
    let globals = runtime.globals();
    let built_in = LayoutConfig::default();
    let padding = read_padding(&globals, built_in.padding)?;
    let gap = read_number(&globals, "gap")?.unwrap_or(built_in.gap);
    let backdrop_spread = read_number(&globals, "backdropSpread")?.unwrap_or_else(|| gap / 2.0);
    let offscreen_corner = read_offscreen_corner(&globals)?.unwrap_or(built_in.offscreen_corner);
    let icon_only_threshold =
        read_size(&globals, "iconOnlyThreshold")?.unwrap_or(built_in.icon_only_threshold);
    let snapshot_refresh_interval_ms = read_whole_number(&globals, "snapshotRefreshIntervalMs")?
        .unwrap_or(built_in.snapshot_refresh_interval_ms);
    let min_container_size =
        read_size(&globals, "minContainerSize")?.unwrap_or(built_in.min_container_size);
    let window_corner_radius =
        read_number(&globals, "windowCornerRadius")?.unwrap_or(built_in.window_corner_radius);
    let focus_wrapping = read_focus_wrapping(&globals)?.unwrap_or(built_in.focus_wrapping);
    let key_bindings = read_key_bindings(&globals)?;

    Ok(LayoutConfig {
        padding,
        gap,
        backdrop_spread,
        offscreen_corner,
        icon_only_threshold,
        snapshot_refresh_interval_ms,
        min_container_size,
        window_corner_radius,
        focus_wrapping,
        key_bindings,
    })
}

pub fn parse_bindings(source: &str) -> Result<Vec<KeyBinding>, ConfigError> {
    Ok(parse_source(source, "config.lua")?.key_bindings)
}

pub fn load_from_source(source: &str, bundled_source: Option<&str>) -> LayoutConfig {
    match parse_source(source, "config.lua") {
        Ok(config) => config,
        Err(error) => {
            eprintln!("spool: config error in config.lua: {error}; using bundled defaults.");
            parse_bundled_or_default(bundled_source)
        }
    }
}

pub(crate) fn parse_bundled_or_default(bundled_source: Option<&str>) -> LayoutConfig {
    let Some(bundled_source) = bundled_source else {
        eprintln!(
            "spool: bundled default error: the bundled default configuration is missing; using built-in defaults."
        );
        return LayoutConfig::default();
    };
    match parse_source(bundled_source, "default.lua") {
        Ok(config) => config,
        Err(error) => {
            eprintln!("spool: bundled default error: {error}; using built-in defaults.");
            LayoutConfig::default()
        }
    }
}

fn read_padding(globals: &Table, built_in: LayoutPadding) -> Result<LayoutPadding, ConfigError> {
    match global(globals, "padding")? {
        Value::Nil => Ok(built_in),
        Value::Table(table) => Ok(LayoutPadding {
            top: read_table_number(&table, "top")?.unwrap_or(built_in.top),
            bottom: read_table_number(&table, "bottom")?.unwrap_or(built_in.bottom),
            left: read_table_number(&table, "left")?.unwrap_or(built_in.left),
            right: read_table_number(&table, "right")?.unwrap_or(built_in.right),
        }),
        value => Err(type_mismatch("padding", "table", &value)),
    }
}

fn read_size(globals: &Table, name: &str) -> Result<Option<Size>, ConfigError> {
    match global(globals, name)? {
        Value::Nil => Ok(None),
        Value::Table(table) => {
            let width = read_table_number(&table, "width")?
                .ok_or_else(|| prefixed(format!("{name}.width is missing, expected a number")))?;
            let height = read_table_number(&table, "height")?
                .ok_or_else(|| prefixed(format!("{name}.height is missing, expected a number")))?;
            Ok(Some(Size::new(width, height)))
        }
        value => Err(type_mismatch(name, "table", &value)),
    }
}

fn read_number(globals: &Table, name: &str) -> Result<Option<f64>, ConfigError> {
    match global(globals, name)? {
        Value::Nil => Ok(None),
        Value::Number(number) => Ok(Some(number)),
        Value::Integer(number) => Ok(Some(number as f64)),
        value => Err(prefixed(format!(
            "global '{name}' is {}, expected a number",
            value.type_name()
        ))),
    }
}

fn read_whole_number(globals: &Table, name: &str) -> Result<Option<i64>, ConfigError> {
    let Some(number) = read_number(globals, name)? else {
        return Ok(None);
    };
    if !number.is_finite() || number.fract() != 0.0 || number.abs() >= i64::MAX as f64 {
        return Err(prefixed(format!(
            "{name} is {number}, expected a whole number"
        )));
    }
    Ok(Some(number as i64))
}

fn read_table_number(table: &Table, field: &str) -> Result<Option<f64>, ConfigError> {
    match table.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::Number(number) => Ok(Some(number)),
        Value::Integer(number) => Ok(Some(number as f64)),
        value => Err(prefixed(format!(
            "field '{field}' is {}, expected a number",
            value.type_name()
        ))),
    }
}

fn read_focus_wrapping(globals: &Table) -> Result<Option<FocusWrapping>, ConfigError> {
    match global(globals, "focusWrapping")? {
        Value::Nil => Ok(None),
        Value::String(value) => {
            let value = value.to_str()?.to_owned();
            FocusWrapping::parse(&value).map(Some).ok_or_else(|| {
                prefixed(format!(
                    "focusWrapping is \"{value}\", expected off, on, force or workspace"
                ))
            })
        }
        Value::Boolean(value) => Ok(Some(if value {
            FocusWrapping::On
        } else {
            FocusWrapping::Off
        })),
        value => Err(type_mismatch("focusWrapping", "string", &value)),
    }
}

fn read_offscreen_corner(globals: &Table) -> Result<Option<OffscreenCorner>, ConfigError> {
    match global(globals, "offscreenCorner")? {
        Value::Nil => Ok(None),
        Value::String(value) => {
            let value = value.to_str()?.to_owned();
            OffscreenCorner::parse(&value).map(Some).ok_or_else(|| {
                prefixed(format!(
                    "offscreenCorner is \"{value}\", expected bottomLeft, bottomRight, left or right"
                ))
            })
        }
        value => Err(type_mismatch("offscreenCorner", "string", &value)),
    }
}

fn read_key_bindings(globals: &Table) -> Result<Vec<KeyBinding>, ConfigError> {
    let keys = match global(globals, "keys")? {
        Value::Nil => return Ok(Vec::new()),
        Value::Table(table) => table,
        value => return Err(type_mismatch("keys", "table", &value)),
    };
    let count = keys.raw_len();
    if count == 0 {
        if keys.clone().pairs::<Value, Value>().next().is_some() {
            return Err(prefixed(
                "keys is a table but not a list, expected { { chord = …, action = … }, … }",
            ));
        }
        return Ok(Vec::new());
    }

    let mut bindings = Vec::with_capacity(count);
    let mut positions_by_chord = HashMap::new();
    for index in 1..=count {
        let entry = match keys.raw_get::<Value>(index)? {
            Value::Table(table) => table,
            value => {
                return Err(prefixed(format!(
                    "keys[{index}] is {}, expected a table with chord and action fields",
                    value.type_name()
                )));
            }
        };
        let chord_text = read_key_field(&entry, index, "chord")?;
        let action_text = read_key_field(&entry, index, "action")?;
        let chord = KeyChord::parse(&chord_text).map_err(|error| {
            prefixed(format!("keys[{index}].chord is \"{chord_text}\": {error}"))
        })?;
        let action = HotkeyAction::parse(&action_text).ok_or_else(|| {
            let accepted = HotkeyAction::ALL
                .iter()
                .map(|action| action.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            prefixed(format!(
                "keys[{index}].action is \"{action_text}\", expected one of {accepted}"
            ))
        })?;
        if let Some(earlier) = positions_by_chord.insert(chord, index) {
            return Err(prefixed(format!(
                "keys[{index}].chord \"{chord}\" is already bound at keys[{earlier}]; each chord can appear once"
            )));
        }
        bindings.push(KeyBinding { chord, action });
    }
    Ok(bindings)
}

fn read_key_field(entry: &Table, index: usize, field: &str) -> Result<String, ConfigError> {
    match entry.get::<Value>(field)? {
        Value::String(value) => Ok(value.to_str()?.to_owned()),
        Value::Nil => Err(prefixed(format!(
            "keys[{index}].{field} is missing, expected a string"
        ))),
        value => Err(prefixed(format!(
            "keys[{index}].{field} is {}, expected a string",
            value.type_name()
        ))),
    }
}

fn global(globals: &Table, name: &str) -> Result<Value, ConfigError> {
    globals.get(name).map_err(ConfigError::from)
}

fn type_mismatch(name: &str, expected: &str, value: &Value) -> ConfigError {
    prefixed(format!(
        "{name} is {}, expected {expected}",
        value.type_name()
    ))
}

fn prefixed(message: impl AsRef<str>) -> ConfigError {
    let message = message.as_ref();
    if message.starts_with("config.lua:") {
        ConfigError::new(message)
    } else {
        ConfigError::new(format!("config.lua: {message}"))
    }
}

impl From<mlua::Error> for ConfigError {
    fn from(error: mlua::Error) -> Self {
        crate::lua::mlua_error_for_config(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{load_from_source, parse_bindings, parse_source};
    use spool_domain::{FocusWrapping, HotkeyAction, KeyModifiers, LayoutConfig, LayoutPadding};

    #[test]
    fn bundled_default_has_documented_layout_values_and_twelve_bindings() {
        let config = parse_source(crate::bundled_default(), "config.lua").unwrap();
        let defaults = LayoutConfig::default();
        assert_eq!(
            config.padding,
            LayoutPadding {
                top: 12.0,
                bottom: 12.0,
                left: 12.0,
                right: 12.0
            }
        );
        assert_eq!(config.gap, 12.0);
        assert_eq!(config.backdrop_spread, 6.0);
        assert_eq!(config.focus_wrapping, FocusWrapping::Off);
        assert_eq!(config.icon_only_threshold, defaults.icon_only_threshold);
        assert_eq!(config.min_container_size, defaults.min_container_size);
        assert_eq!(config.window_corner_radius, 10.0);
        assert_eq!(config.snapshot_refresh_interval_ms, 500);
        assert_eq!(config.offscreen_corner, defaults.offscreen_corner);
        assert_eq!(config.key_bindings.len(), 12);
        assert_eq!(config.key_bindings[0].action, HotkeyAction::Reconcile);
    }

    #[test]
    fn partial_values_keep_built_in_defaults_and_derive_spread_from_gap() {
        let config = parse_source("padding = { top = 4 }\ngap = 20", "config.lua").unwrap();
        assert_eq!(
            config.padding,
            LayoutPadding {
                top: 4.0,
                bottom: 12.0,
                left: 12.0,
                right: 12.0
            }
        );
        assert_eq!(config.gap, 20.0);
        assert_eq!(config.backdrop_spread, 10.0);
        assert_eq!(config.focus_wrapping, FocusWrapping::Off);
        assert!(config.key_bindings.is_empty());

        let explicit = parse_source("gap = 20\nbackdropSpread = 3", "config.lua").unwrap();
        assert_eq!(explicit.backdrop_spread, 3.0);
    }

    #[test]
    fn empty_comment_only_and_unknown_globals_keep_defaults() {
        for source in [
            "",
            "-- nothing here\n\n",
            "futureField = 1\nother = { nested = true }",
        ] {
            let config = parse_source(source, "config.lua").unwrap();
            assert_eq!(config.gap, 12.0);
            assert_eq!(config.padding, LayoutPadding::default());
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
            "gap = 'wide'",
            "padding = 12",
            "iconOnlyThreshold = { width = 200 }",
            "offscreenCorner = 'nowhere'",
            "focusWrapping = 'sometimes'",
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
    fn load_from_source_falls_back_to_the_bundled_chunk_then_built_in_defaults() {
        let bundled = "gap = 37\nkeys = { { chord = 'cmd+alt+r', action = 'reconcile' } }";
        let config = load_from_source("gap = 40\nwindowCornerRadius = 'round'", Some(bundled));
        assert_eq!(config.gap, 37.0);
        assert_eq!(config.backdrop_spread, 18.5);
        assert_eq!(config.key_bindings[0].action, HotkeyAction::Reconcile);

        let final_fallback = load_from_source("gap = )", None);
        assert_eq!(final_fallback.gap, 12.0);
        assert_eq!(final_fallback.key_bindings.len(), 0);
    }
}
