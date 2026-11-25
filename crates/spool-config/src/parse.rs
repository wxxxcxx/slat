use crate::ConfigError;
use crate::lua::LuaRuntime;
use mlua::{Table, Value};
use spool_domain::{
    BackdropColor, BackdropConfig, BackdropStateConfig, FocusWrapping, HotkeyAction, HotkeyCommand,
    KeyBinding, KeyChord, LayoutConfig, LayoutPadding, OffscreenCorner, PresentationColor,
    RATIO_SHARE_MAX, RATIO_SHARE_MIN, Size, StandInControlsConfig,
};
use std::collections::HashMap;

pub fn parse_source(source: &str, chunk_name: &str) -> Result<LayoutConfig, ConfigError> {
    let mut runtime = LuaRuntime::new()?;
    runtime.evaluate(source, chunk_name)?;
    let globals = runtime.globals();
    let built_in = LayoutConfig::default();
    let space_padding = read_padding(&globals, built_in.space_padding)?;
    let container_padding = read_non_negative_number(&globals, "containerPadding")?
        .unwrap_or(built_in.container_padding);
    warn_legacy_layout_globals(&globals);
    let loop_hz = read_loop_hz(&globals)?.unwrap_or(built_in.loop_hz);
    let floating_move_step =
        read_positive_number(&globals, "floatingMoveStep")?.unwrap_or(built_in.floating_move_step);
    let offscreen_corner = read_offscreen_corner(&globals)?.unwrap_or(built_in.offscreen_corner);
    let snapshot_refresh_interval_ms = read_whole_number(&globals, "snapshotRefreshIntervalMs")?
        .unwrap_or(built_in.snapshot_refresh_interval_ms);
    let min_container_size =
        read_size(&globals, "minContainerSize")?.unwrap_or(built_in.min_container_size);
    let window_corner_radius =
        read_number(&globals, "windowCornerRadius")?.unwrap_or(built_in.window_corner_radius);
    let focus_wrapping = read_focus_wrapping(&globals)?.unwrap_or(built_in.focus_wrapping);
    let backdrop = read_backdrop(&globals, &built_in.backdrop)?;
    let standin_controls = read_standin_controls(&globals, &built_in.standin_controls)?;
    let ratio_presets = read_ratio_presets(&globals)?.unwrap_or(built_in.ratio_presets);
    let ratio_step = read_ratio_step(&globals)?.unwrap_or(built_in.ratio_step);
    let key_bindings = read_key_bindings(&globals)?;

    Ok(LayoutConfig {
        space_padding,
        container_padding,
        loop_hz,
        floating_move_step,
        offscreen_corner,
        snapshot_refresh_interval_ms,
        min_container_size,
        window_corner_radius,
        focus_wrapping,
        backdrop,
        standin_controls,
        ratio_presets,
        ratio_step,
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
    match global(globals, "spacePadding")? {
        Value::Nil => Ok(built_in),
        Value::Table(table) => Ok(LayoutPadding {
            top: read_table_number(&table, "top")?.unwrap_or(built_in.top),
            bottom: read_table_number(&table, "bottom")?.unwrap_or(built_in.bottom),
            left: read_table_number(&table, "left")?.unwrap_or(built_in.left),
            right: read_table_number(&table, "right")?.unwrap_or(built_in.right),
        }),
        value => Err(type_mismatch("spacePadding", "table", &value)),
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

fn read_backdrop(
    globals: &Table,
    built_in: &BackdropConfig,
) -> Result<BackdropConfig, ConfigError> {
    let table = match global(globals, "backdrop")? {
        Value::Nil => return Ok(built_in.clone()),
        Value::Table(table) => table,
        value => return Err(type_mismatch("backdrop", "table", &value)),
    };
    for pair in table.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let Value::String(key) = key else {
            return Err(prefixed("backdrop has a non-string field name"));
        };
        let key = key.to_str()?.to_owned();
        if !matches!(
            key.as_str(),
            "enabled"
                | "focus"
                | "dragSource"
                | "dragTarget"
                | "dragTargetActive"
                | "splitResize"
                | "maximized"
        ) {
            return Err(prefixed(format!("backdrop has unknown field '{key}'")));
        }
    }
    let enabled = match table.get::<Value>("enabled")? {
        Value::Nil => built_in.enabled,
        Value::Boolean(value) => value,
        value => {
            return Err(prefixed(format!(
                "backdrop.enabled is {}, expected a boolean",
                value.type_name()
            )));
        }
    };
    Ok(BackdropConfig {
        enabled,
        focus: read_backdrop_state(&table, "focus", built_in.focus)?,
        drag_source: read_backdrop_state(&table, "dragSource", built_in.drag_source)?,
        drag_target: read_backdrop_state(&table, "dragTarget", built_in.drag_target)?,
        drag_target_active: read_backdrop_state(
            &table,
            "dragTargetActive",
            built_in.drag_target_active,
        )?,
        split_resize: read_backdrop_state(&table, "splitResize", built_in.split_resize)?,
        maximized: read_backdrop_state(&table, "maximized", built_in.maximized)?,
    })
}

fn read_standin_controls(
    globals: &Table,
    built_in: &StandInControlsConfig,
) -> Result<StandInControlsConfig, ConfigError> {
    let table = match global(globals, "standinControls")? {
        Value::Nil => return Ok(*built_in),
        Value::Table(table) => table,
        value => return Err(type_mismatch("standinControls", "table", &value)),
    };
    for pair in table.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let Value::String(key) = key else {
            return Err(prefixed("standinControls has a non-string field name"));
        };
        let key = key.to_str()?.to_owned();
        if !matches!(key.as_str(), "enabled" | "blur") {
            return Err(prefixed(format!(
                "standinControls has unknown field '{key}'"
            )));
        }
    }
    let boolean = |field: &str, fallback: bool| -> Result<bool, ConfigError> {
        match table.get::<Value>(field)? {
            Value::Nil => Ok(fallback),
            Value::Boolean(value) => Ok(value),
            value => Err(prefixed(format!(
                "standinControls.{field} is {}, expected a boolean",
                value.type_name()
            ))),
        }
    };
    Ok(StandInControlsConfig {
        enabled: boolean("enabled", built_in.enabled)?,
        blur: boolean("blur", built_in.blur)?,
    })
}

fn read_backdrop_state(
    table: &Table,
    name: &str,
    built_in: BackdropStateConfig,
) -> Result<BackdropStateConfig, ConfigError> {
    let state = match table.get::<Value>(name)? {
        Value::Nil => return Ok(built_in),
        Value::Table(state) => state,
        value => {
            return Err(prefixed(format!(
                "backdrop.{name} is {}, expected a table",
                value.type_name()
            )));
        }
    };
    for pair in state.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let Value::String(key) = key else {
            return Err(prefixed(format!(
                "backdrop.{name} has a non-string field name"
            )));
        };
        let key = key.to_str()?.to_owned();
        if !matches!(key.as_str(), "background" | "border") {
            return Err(prefixed(format!(
                "backdrop.{name} has unknown field '{key}'"
            )));
        }
    }
    Ok(BackdropStateConfig {
        background: read_backdrop_color(&state, name, "background")?.unwrap_or(built_in.background),
        border: read_backdrop_color(&state, name, "border")?.unwrap_or(built_in.border),
    })
}

fn read_backdrop_color(
    state: &Table,
    state_name: &str,
    field: &str,
) -> Result<Option<BackdropColor>, ConfigError> {
    match state.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::String(value) => {
            let text = value.to_str()?.to_owned();
            parse_backdrop_color(&text).map(Some).ok_or_else(|| {
                prefixed(format!(
                    "backdrop.{state_name}.{field} is \"{text}\", expected \"none\", \"white\", \"label\", \"accent\", #RRGGBB or #RRGGBBAA"
                ))
            })
        }
        value => Err(prefixed(format!(
            "backdrop.{state_name}.{field} is {}, expected a string",
            value.type_name()
        ))),
    }
}

fn parse_backdrop_color(text: &str) -> Option<BackdropColor> {
    match text {
        "none" => return Some(BackdropColor::None),
        "white" => return Some(BackdropColor::Semantic(PresentationColor::White)),
        "label" => return Some(BackdropColor::Semantic(PresentationColor::Label)),
        "accent" => return Some(BackdropColor::Semantic(PresentationColor::Accent)),
        _ => {}
    }
    let hex = text.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |start: usize| u8::from_str_radix(&hex[start..start + 2], 16).ok();
    match hex.len() {
        6 => Some(BackdropColor::Rgba(
            channel(0)?,
            channel(2)?,
            channel(4)?,
            255,
        )),
        8 => Some(BackdropColor::Rgba(
            channel(0)?,
            channel(2)?,
            channel(4)?,
            channel(6)?,
        )),
        _ => None,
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

fn read_non_negative_number(globals: &Table, name: &str) -> Result<Option<f64>, ConfigError> {
    let Some(value) = read_number(globals, name)? else {
        return Ok(None);
    };
    if !value.is_finite() || value < 0.0 {
        return Err(prefixed(format!(
            "{name} is {value}, expected a finite number greater than or equal to zero"
        )));
    }
    Ok(Some(value))
}

/// Layout spacing used to be `padding` + `gap` + `backdropSpread`. Those
/// globals are ignored now; warn instead of silently changing the layout.
fn warn_legacy_layout_globals(globals: &Table) {
    if let Ok(Value::Number(gap)) = globals.get::<Value>("gap") {
        eprintln!(
            "spool: config: 'gap' is no longer read; set containerPadding = {} to keep the old window spacing.",
            gap / 2.0
        );
    }
    if !matches!(globals.get::<Value>("padding"), Ok(Value::Nil)) {
        eprintln!(
            "spool: config: 'padding' was renamed to 'spacePadding'; move the table to spacePadding."
        );
    }
    if !matches!(globals.get::<Value>("backdropSpread"), Ok(Value::Nil)) {
        eprintln!(
            "spool: config: 'backdropSpread' is no longer read; the focus backdrop now fills containerPadding."
        );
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

fn read_positive_number(globals: &Table, name: &str) -> Result<Option<f64>, ConfigError> {
    let Some(value) = read_number(globals, name)? else {
        return Ok(None);
    };
    if !value.is_finite() || value <= 0.0 {
        return Err(prefixed(format!(
            "{name} is {value}, expected a finite number greater than zero"
        )));
    }
    Ok(Some(value))
}

fn read_ratio_step(globals: &Table) -> Result<Option<f64>, ConfigError> {
    let Some(value) = read_number(globals, "ratioStep")? else {
        return Ok(None);
    };
    if !value.is_finite() || value <= 0.0 || value >= 1.0 {
        return Err(prefixed(format!(
            "ratioStep is {value}, expected a finite number greater than 0 and less than 1"
        )));
    }
    Ok(Some(value))
}

fn read_ratio_presets(globals: &Table) -> Result<Option<Vec<f64>>, ConfigError> {
    let presets = match global(globals, "ratioPresets")? {
        Value::Nil => return Ok(None),
        Value::Table(table) => table,
        value => return Err(type_mismatch("ratioPresets", "table", &value)),
    };
    let count = presets.raw_len();
    if count == 0 {
        if presets.clone().pairs::<Value, Value>().next().is_some() {
            return Err(prefixed(
                "ratioPresets is a table but not a list, expected an ascending list such as { 0.2, 0.5, 0.8 }",
            ));
        }
        return Err(prefixed(
            "ratioPresets is empty, expected a non-empty ascending list within 0.1 through 0.9",
        ));
    }
    let mut values = Vec::with_capacity(count);
    for index in 1..=count {
        let value = match presets.raw_get::<Value>(index)? {
            Value::Number(number) => number,
            Value::Integer(number) => number as f64,
            other => {
                return Err(prefixed(format!(
                    "ratioPresets[{index}] is {}, expected a number",
                    other.type_name()
                )));
            }
        };
        if !value.is_finite() || !(RATIO_SHARE_MIN..=RATIO_SHARE_MAX).contains(&value) {
            return Err(prefixed(format!(
                "ratioPresets[{index}] is {value}, expected a finite number from {RATIO_SHARE_MIN} through {RATIO_SHARE_MAX}"
            )));
        }
        if let Some(previous) = values.last()
            && *previous >= value
        {
            return Err(prefixed(format!(
                "ratioPresets[{index}] is {value}, expected strictly greater than the previous value {previous}"
            )));
        }
        values.push(value);
    }
    Ok(Some(values))
}

fn read_loop_hz(globals: &Table) -> Result<Option<u32>, ConfigError> {
    let Some(value) = read_whole_number(globals, "loopHz")? else {
        return Ok(None);
    };
    if !(1..=120).contains(&value) {
        return Err(prefixed(format!(
            "loopHz is {value}, expected an integer from 1 through 120"
        )));
    }
    Ok(Some(value as u32))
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
        let allowed_fields = [
            "chord",
            "action",
            "direction",
            "spaceId",
            "index",
            "displayId",
            "follow",
        ];
        for pair in entry.clone().pairs::<Value, Value>() {
            let (key, _) = pair?;
            let Value::String(key) = key else {
                return Err(prefixed(format!(
                    "keys[{index}] has a non-string field name"
                )));
            };
            let key = key.to_str()?.to_owned();
            if !allowed_fields.contains(&key.as_str()) {
                return Err(prefixed(format!("keys[{index}] has unknown field '{key}'")));
            }
        }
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
        let direction = read_optional_key_string(&entry, "direction")?;
        let space_id = read_optional_key_string(&entry, "spaceId")?;
        let space_index = read_optional_key_index(&entry, "index")?;
        let display_id = read_optional_key_string(&entry, "displayId")?;
        let follow = read_optional_key_bool(&entry, "follow")?;
        let command = HotkeyCommand::from_parts(
            action,
            direction.as_deref(),
            space_id.as_deref(),
            space_index,
            display_id.as_deref(),
            follow,
        )
        .map_err(|error| prefixed(format!("keys[{index}]: {error}")))?;
        if let Some(earlier) = positions_by_chord.insert(chord, index) {
            return Err(prefixed(format!(
                "keys[{index}].chord \"{chord}\" is already bound at keys[{earlier}]; each chord can appear once"
            )));
        }
        bindings.push(KeyBinding { chord, command });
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

fn read_optional_key_string(entry: &Table, field: &str) -> Result<Option<String>, ConfigError> {
    match entry.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::String(value) => Ok(Some(value.to_str()?.to_owned())),
        value => Err(prefixed(format!(
            "key field '{field}' is {}, expected a string",
            value.type_name()
        ))),
    }
}

fn read_optional_key_bool(entry: &Table, field: &str) -> Result<Option<bool>, ConfigError> {
    match entry.get::<Value>(field)? {
        Value::Nil => Ok(None),
        Value::Boolean(value) => Ok(Some(value)),
        value => Err(prefixed(format!(
            "key field '{field}' is {}, expected a boolean",
            value.type_name()
        ))),
    }
}

fn read_optional_key_index(entry: &Table, field: &str) -> Result<Option<usize>, ConfigError> {
    let value = match entry.get::<Value>(field)? {
        Value::Nil => return Ok(None),
        Value::Integer(value) => value,
        Value::Number(value) if value.fract() == 0.0 => value as i64,
        value => {
            return Err(prefixed(format!(
                "key field '{field}' is {}, expected a positive integer",
                value.type_name()
            )));
        }
    };
    usize::try_from(value)
        .ok()
        .filter(|value| *value > 0)
        .map(Some)
        .ok_or_else(|| prefixed(format!("key field '{field}' must be 1 or greater")))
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
    use spool_domain::{
        BackdropColor, DisplayId, DisplayTarget, FocusDirection, FocusWrapping, HotkeyCommand,
        KeyModifiers, LayoutConfig, LayoutPadding, PresentationColor, SpaceId, SpaceStep,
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
        assert!(config.key_bindings.is_empty());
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
}
