//! The single canonical-document validator.
//!
//! Every front-end produces the same `ConfigValue` tree; only this module
//! assigns meaning to it. It produces `LayoutConfig` plus the window-rule
//! configuration, or one positioned error that makes the caller fall back to
//! the bundled defaults as a whole.

use crate::ConfigError;
use crate::parse::ConfigDocument;
use crate::value::{ConfigValue, ObjectEntry, SourceSpan, ValueKind, field_path, index_path};
use spool_domain::{
    BackdropColor, BackdropConfig, BackdropStateConfig, FocusWrapping, HotkeyAction, HotkeyCommand,
    KeyBinding, KeyChord, LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig, LayoutPadding,
    OffscreenCorner, PresentationColor, RATIO_SHARE_MAX, RATIO_SHARE_MIN, RuleAction, RuleMatch,
    RuleSet, RuleSpaceTarget, SPACE_STRETCH_DURATION_MAX_MS, Size, SpaceId, SpaceSwitchAnimation,
    StandInControlsConfig, TitlePattern, WindowRule,
};
use std::collections::HashMap;

const SUPPORTED_SCHEMA_VERSION: i64 = 1;
const KEY_FIELDS: [&str; 7] = [
    "chord",
    "action",
    "direction",
    "spaceId",
    "index",
    "displayId",
    "follow",
];
const WINDOW_RULE_FIELDS: [&str; 3] = ["enabled", "adoptExisting", "rules"];
const WINDOW_RULE_ITEM_FIELDS: [&str; 3] = ["name", "match", "action"];
const RULE_MATCH_FIELDS: [&str; 8] = [
    "bundleId",
    "appName",
    "title",
    "titleRegex",
    "subrole",
    "firstWindowOfApp",
    "fullscreen",
    "minimized",
];
const RULE_ACTION_FIELDS: [&str; 5] = ["floating", "ignore", "space", "slot", "follow"];
const RULE_SPACE_FIELDS: [&str; 2] = ["id", "index"];

pub(crate) fn validate_document(
    root: &ConfigValue,
    source_name: &str,
) -> Result<ConfigDocument, ConfigError> {
    let validator = Validator { source_name };
    let entries = validator.root_object(root)?;
    let built_in = LayoutConfig::default();

    validator.schema_version(entries)?;

    let space_padding = match Validator::field(entries, "spacePadding") {
        Some(value) => validator.padding(value, "spacePadding", built_in.space_padding)?,
        None => built_in.space_padding,
    };
    let container_padding = match Validator::field(entries, "containerPadding") {
        Some(value) => validator.non_negative_number(value, "containerPadding")?,
        None => built_in.container_padding,
    };
    let loop_hz = match Validator::field(entries, "loopHz") {
        Some(value) => validator.loop_hz(value)?,
        None => built_in.loop_hz,
    };
    let floating_move_step = match Validator::field(entries, "floatingMoveStep") {
        Some(value) => validator.positive_number(value, "floatingMoveStep")?,
        None => built_in.floating_move_step,
    };
    let offscreen_corner = match Validator::field(entries, "offscreenCorner") {
        Some(value) => validator.offscreen_corner(value)?,
        None => built_in.offscreen_corner,
    };
    let snapshot_refresh_interval_ms = match Validator::field(entries, "snapshotRefreshIntervalMs")
    {
        Some(value) => validator.whole_number(value, "snapshotRefreshIntervalMs")?,
        None => built_in.snapshot_refresh_interval_ms,
    };
    let min_container_size = match Validator::field(entries, "minContainerSize") {
        Some(value) => validator.size(value, "minContainerSize")?,
        None => built_in.min_container_size,
    };
    let window_corner_radius = match Validator::field(entries, "windowCornerRadius") {
        Some(value) => validator.number(value, "windowCornerRadius")?,
        None => built_in.window_corner_radius,
    };
    let focus_wrapping = match Validator::field(entries, "focusWrapping") {
        Some(value) => validator.focus_wrapping(value)?,
        None => built_in.focus_wrapping,
    };
    let backdrop = match Validator::field(entries, "backdrop") {
        Some(value) => validator.backdrop(value, "backdrop", &built_in.backdrop)?,
        None => built_in.backdrop.clone(),
    };
    let standin_controls = match Validator::field(entries, "standinControls") {
        Some(value) => {
            validator.standin_controls(value, "standinControls", built_in.standin_controls)?
        }
        None => built_in.standin_controls,
    };
    let ratio_presets = match Validator::field(entries, "ratioPresets") {
        Some(value) => validator.ratio_presets(value)?,
        None => built_in.ratio_presets.clone(),
    };
    let ratio_step = match Validator::field(entries, "ratioStep") {
        Some(value) => validator.ratio_step(value)?,
        None => built_in.ratio_step,
    };
    let window_frame_animation = match Validator::field(entries, "windowFrameAnimation") {
        Some(value) => validator.bool(value, "windowFrameAnimation")?,
        None => built_in.window_frame_animation,
    };
    let layout_transition_animation = match Validator::field(entries, "layoutTransitionAnimation") {
        Some(value) => validator.bool(value, "layoutTransitionAnimation")?,
        None => built_in.layout_transition_animation,
    };
    let layout_transition_duration_ms =
        match Validator::field(entries, "layoutTransitionDurationMs") {
            Some(value) => validator.layout_transition_duration_ms(value)?,
            None => built_in.layout_transition_duration_ms,
        };
    let space_switch_animation = match Validator::field(entries, "spaceSwitchAnimation") {
        Some(value) => validator.space_switch_animation(value)?,
        None => built_in.space_switch_animation,
    };
    let space_stretch_duration_ms = match Validator::field(entries, "spaceStretchDurationMs") {
        Some(value) => validator.space_stretch_duration_ms(value)?,
        None => built_in.space_stretch_duration_ms,
    };
    let key_bindings = validator.key_bindings(entries)?;
    let rule_set = validator.window_rules(entries)?;

    Ok(ConfigDocument {
        layout: LayoutConfig {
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
            window_frame_animation,
            layout_transition_animation,
            layout_transition_duration_ms,
            space_switch_animation,
            space_stretch_duration_ms,
            key_bindings,
        },
        rule_set,
    })
}

struct Validator<'a> {
    source_name: &'a str,
}

impl Validator<'_> {
    fn root_object<'v>(&self, root: &'v ConfigValue) -> Result<&'v [ObjectEntry], ConfigError> {
        match &root.kind {
            ValueKind::Object(entries) => Ok(entries),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                root,
                "",
                format!(
                    "expected an object at the config root, found {}",
                    root.type_name()
                ),
            )),
        }
    }

    /// A missing field and an explicit `null` both mean "use the default".
    fn field<'v>(entries: &'v [ObjectEntry], name: &str) -> Option<&'v ConfigValue> {
        entries
            .iter()
            .find(|entry| entry.key == name)
            .map(|entry| &entry.value)
            .filter(|value| !matches!(value.kind, ValueKind::Null))
    }

    fn error(&self, span: Option<SourceSpan>, path: &str, message: impl AsRef<str>) -> ConfigError {
        let label = if path.is_empty() { "config" } else { path };
        match span {
            Some(span) => ConfigError::new(format!(
                "{}:{}:{}: {label}: {}",
                self.source_name,
                span.line,
                span.column,
                message.as_ref()
            )),
            None => ConfigError::new(format!(
                "{}: {label}: {}",
                self.source_name,
                message.as_ref()
            )),
        }
    }

    fn value_error(
        &self,
        value: &ConfigValue,
        path: &str,
        message: impl AsRef<str>,
    ) -> ConfigError {
        self.error(value.span, path, message)
    }

    fn key_error(&self, entry: &ObjectEntry, path: &str, message: impl AsRef<str>) -> ConfigError {
        self.error(entry.key_span, path, message)
    }

    fn object<'v>(
        &self,
        value: &'v ConfigValue,
        path: &str,
    ) -> Result<&'v [ObjectEntry], ConfigError> {
        match &value.kind {
            ValueKind::Object(entries) => Ok(entries),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected an object, found {}", value.type_name()),
            )),
        }
    }

    fn array<'v>(
        &self,
        value: &'v ConfigValue,
        path: &str,
    ) -> Result<&'v [ConfigValue], ConfigError> {
        match &value.kind {
            ValueKind::Array(values) => Ok(values),
            ValueKind::EmptyTable => Ok(&[]),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected an array, found {}", value.type_name()),
            )),
        }
    }

    fn bool(&self, value: &ConfigValue, path: &str) -> Result<bool, ConfigError> {
        match value.kind {
            ValueKind::Bool(value) => Ok(value),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a boolean, found {}", value.type_name()),
            )),
        }
    }

    fn number(&self, value: &ConfigValue, path: &str) -> Result<f64, ConfigError> {
        match value.kind {
            ValueKind::Number(value) => Ok(value),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a number, found {}", value.type_name()),
            )),
        }
    }

    fn non_negative_number(&self, value: &ConfigValue, path: &str) -> Result<f64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number < 0.0 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a finite number greater than or equal to zero, found {number}"),
            ));
        }
        Ok(number)
    }

    fn positive_number(&self, value: &ConfigValue, path: &str) -> Result<f64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number <= 0.0 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a finite number greater than zero, found {number}"),
            ));
        }
        Ok(number)
    }

    fn whole_number(&self, value: &ConfigValue, path: &str) -> Result<i64, ConfigError> {
        let number = self.number(value, path)?;
        if !number.is_finite() || number.fract() != 0.0 || number.abs() >= i64::MAX as f64 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a whole number, found {number}"),
            ));
        }
        Ok(number as i64)
    }

    fn string(&self, value: &ConfigValue, path: &str) -> Result<String, ConfigError> {
        match &value.kind {
            ValueKind::String(value) => Ok(value.clone()),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a string, found {}", value.type_name()),
            )),
        }
    }

    fn schema_version(&self, entries: &[ObjectEntry]) -> Result<(), ConfigError> {
        let Some(value) = Self::field(entries, "schemaVersion") else {
            return Ok(());
        };
        let version = self.whole_number(value, "schemaVersion")?;
        if version != SUPPORTED_SCHEMA_VERSION {
            return Err(self.value_error(
                value,
                "schemaVersion",
                format!(
                    "version {version} is not supported; this build reads schemaVersion {SUPPORTED_SCHEMA_VERSION}"
                ),
            ));
        }
        Ok(())
    }

    fn padding(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: LayoutPadding,
    ) -> Result<LayoutPadding, ConfigError> {
        let entries = self.object(value, path)?;
        let number = |name: &str, fallback: f64| -> Result<f64, ConfigError> {
            match Self::field(entries, name) {
                Some(value) => self.number(value, &field_path(path, name)),
                None => Ok(fallback),
            }
        };
        Ok(LayoutPadding {
            top: number("top", built_in.top)?,
            bottom: number("bottom", built_in.bottom)?,
            left: number("left", built_in.left)?,
            right: number("right", built_in.right)?,
        })
    }

    fn size(&self, value: &ConfigValue, path: &str) -> Result<Size, ConfigError> {
        let entries = self.object(value, path)?;
        let width = Self::field(entries, "width").ok_or_else(|| {
            self.value_error(
                value,
                &field_path(path, "width"),
                "is missing, expected a number",
            )
        })?;
        let height = Self::field(entries, "height").ok_or_else(|| {
            self.value_error(
                value,
                &field_path(path, "height"),
                "is missing, expected a number",
            )
        })?;
        Ok(Size::new(
            self.number(width, &field_path(path, "width"))?,
            self.number(height, &field_path(path, "height"))?,
        ))
    }

    fn focus_wrapping(&self, value: &ConfigValue) -> Result<FocusWrapping, ConfigError> {
        let path = "focusWrapping";
        match &value.kind {
            ValueKind::String(text) => FocusWrapping::parse(text).ok_or_else(|| {
                self.value_error(
                    value,
                    path,
                    format!("expected off, on, force or workspace, found \"{text}\""),
                )
            }),
            ValueKind::Bool(value) => Ok(if *value {
                FocusWrapping::On
            } else {
                FocusWrapping::Off
            }),
            _ => Err(self.value_error(
                value,
                path,
                format!("expected a string, found {}", value.type_name()),
            )),
        }
    }

    fn offscreen_corner(&self, value: &ConfigValue) -> Result<OffscreenCorner, ConfigError> {
        let path = "offscreenCorner";
        let text = self.string(value, path)?;
        OffscreenCorner::parse(&text).ok_or_else(|| {
            self.value_error(
                value,
                path,
                format!("expected bottomLeft, bottomRight, left or right, found \"{text}\""),
            )
        })
    }

    fn backdrop(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: &BackdropConfig,
    ) -> Result<BackdropConfig, ConfigError> {
        let entries = self.object(value, path)?;
        for entry in entries {
            if !matches!(
                entry.key.as_str(),
                "enabled"
                    | "focus"
                    | "dragSource"
                    | "dragTarget"
                    | "dragTargetActive"
                    | "splitResize"
                    | "maximized"
            ) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let enabled = match Self::field(entries, "enabled") {
            Some(value) => self.bool(value, &field_path(path, "enabled"))?,
            None => built_in.enabled,
        };
        Ok(BackdropConfig {
            enabled,
            focus: self.backdrop_state(entries, "focus", path, built_in.focus)?,
            drag_source: self.backdrop_state(entries, "dragSource", path, built_in.drag_source)?,
            drag_target: self.backdrop_state(entries, "dragTarget", path, built_in.drag_target)?,
            drag_target_active: self.backdrop_state(
                entries,
                "dragTargetActive",
                path,
                built_in.drag_target_active,
            )?,
            split_resize: self.backdrop_state(
                entries,
                "splitResize",
                path,
                built_in.split_resize,
            )?,
            maximized: self.backdrop_state(entries, "maximized", path, built_in.maximized)?,
        })
    }

    fn backdrop_state(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
        built_in: BackdropStateConfig,
    ) -> Result<BackdropStateConfig, ConfigError> {
        let Some(value) = Self::field(entries, name) else {
            return Ok(built_in);
        };
        let path = field_path(parent, name);
        let state = self.object(value, &path)?;
        for entry in state {
            if !matches!(entry.key.as_str(), "background" | "border") {
                return Err(self.key_error(entry, &field_path(&path, &entry.key), "unknown field"));
            }
        }
        Ok(BackdropStateConfig {
            background: self.backdrop_color(state, "background", &path, built_in.background)?,
            border: self.backdrop_color(state, "border", &path, built_in.border)?,
        })
    }

    fn backdrop_color(
        &self,
        state: &[ObjectEntry],
        field: &str,
        parent: &str,
        fallback: BackdropColor,
    ) -> Result<BackdropColor, ConfigError> {
        let Some(value) = Self::field(state, field) else {
            return Ok(fallback);
        };
        let path = field_path(parent, field);
        let text = self.string(value, &path)?;
        parse_backdrop_color(&text).ok_or_else(|| {
            self.value_error(
                value,
                &path,
                format!(
                    "expected \"none\", \"white\", \"label\", \"accent\", #RRGGBB or #RRGGBBAA, found \"{text}\""
                ),
            )
        })
    }

    fn standin_controls(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: StandInControlsConfig,
    ) -> Result<StandInControlsConfig, ConfigError> {
        let entries = self.object(value, path)?;
        for entry in entries {
            if !matches!(entry.key.as_str(), "enabled" | "blur") {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let boolean = |name: &str, fallback: bool| -> Result<bool, ConfigError> {
            match Self::field(entries, name) {
                Some(value) => self.bool(value, &field_path(path, name)),
                None => Ok(fallback),
            }
        };
        Ok(StandInControlsConfig {
            enabled: boolean("enabled", built_in.enabled)?,
            blur: boolean("blur", built_in.blur)?,
        })
    }

    fn ratio_presets(&self, value: &ConfigValue) -> Result<Vec<f64>, ConfigError> {
        let path = "ratioPresets";
        let values = self.array(value, path)?;
        if values.is_empty() {
            return Err(self.value_error(
                value,
                path,
                format!(
                    "must be a non-empty ascending list within {RATIO_SHARE_MIN} through {RATIO_SHARE_MAX}"
                ),
            ));
        }
        let mut presets = Vec::with_capacity(values.len());
        for (offset, item) in values.iter().enumerate() {
            let item_path = index_path(path, offset + 1);
            let number = self.number(item, &item_path)?;
            if !number.is_finite() || !(RATIO_SHARE_MIN..=RATIO_SHARE_MAX).contains(&number) {
                return Err(self.value_error(
                    item,
                    &item_path,
                    format!(
                        "expected a finite number from {RATIO_SHARE_MIN} through {RATIO_SHARE_MAX}, found {number}"
                    ),
                ));
            }
            if let Some(previous) = presets.last()
                && *previous >= number
            {
                return Err(self.value_error(
                    item,
                    &item_path,
                    format!(
                        "expected a value strictly greater than the previous value {previous}, found {number}"
                    ),
                ));
            }
            presets.push(number);
        }
        Ok(presets)
    }

    fn ratio_step(&self, value: &ConfigValue) -> Result<f64, ConfigError> {
        let path = "ratioStep";
        let number = self.number(value, path)?;
        if !number.is_finite() || number <= 0.0 || number >= 1.0 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a finite number greater than 0 and less than 1, found {number}"),
            ));
        }
        Ok(number)
    }

    fn space_switch_animation(
        &self,
        value: &ConfigValue,
    ) -> Result<SpaceSwitchAnimation, ConfigError> {
        let path = "spaceSwitchAnimation";
        let text = self.string(value, path)?;
        SpaceSwitchAnimation::parse(&text).ok_or_else(|| {
            self.value_error(
                value,
                path,
                format!("expected one of system, stretch, instant, found \"{text}\""),
            )
        })
    }

    fn space_stretch_duration_ms(&self, value: &ConfigValue) -> Result<u32, ConfigError> {
        let path = "spaceStretchDurationMs";
        let number = self.whole_number(value, path)?;
        if number < 0 || number > SPACE_STRETCH_DURATION_MAX_MS as i64 {
            return Err(self.value_error(
                value,
                path,
                format!(
                    "expected an integer from 0 through {}, found {number}",
                    SPACE_STRETCH_DURATION_MAX_MS
                ),
            ));
        }
        Ok(number as u32)
    }

    fn layout_transition_duration_ms(&self, value: &ConfigValue) -> Result<u32, ConfigError> {
        let path = "layoutTransitionDurationMs";
        let number = self.whole_number(value, path)?;
        if number < 0 || number > LAYOUT_TRANSITION_DURATION_MAX_MS as i64 {
            return Err(self.value_error(
                value,
                path,
                format!(
                    "expected an integer from 0 through {}, found {number}",
                    LAYOUT_TRANSITION_DURATION_MAX_MS
                ),
            ));
        }
        Ok(number as u32)
    }

    fn loop_hz(&self, value: &ConfigValue) -> Result<u32, ConfigError> {
        let path = "loopHz";
        let value_number = self.whole_number(value, path)?;
        if !(1..=120).contains(&value_number) {
            return Err(self.value_error(
                value,
                path,
                format!("expected an integer from 1 through 120, found {value_number}"),
            ));
        }
        Ok(value_number as u32)
    }

    fn key_bindings(&self, entries: &[ObjectEntry]) -> Result<Vec<KeyBinding>, ConfigError> {
        let Some(value) = Self::field(entries, "keys") else {
            return Ok(Vec::new());
        };
        let items = self.array(value, "keys")?;
        let mut bindings = Vec::with_capacity(items.len());
        let mut positions_by_chord = HashMap::new();
        for (offset, item) in items.iter().enumerate() {
            let index = offset + 1;
            let path = index_path("keys", index);
            let fields = self.object(item, &path)?;
            for entry in fields {
                if !KEY_FIELDS.contains(&entry.key.as_str()) {
                    return Err(self.key_error(
                        entry,
                        &field_path(&path, &entry.key),
                        "unknown field",
                    ));
                }
            }
            let chord_text = self.required_string(item, fields, "chord", &path)?;
            let action_text = self.required_string(item, fields, "action", &path)?;
            let chord = KeyChord::parse(&chord_text).map_err(|error| {
                self.error(
                    item.span,
                    &field_path(&path, "chord"),
                    format!("found \"{chord_text}\": {error}"),
                )
            })?;
            let action = HotkeyAction::parse(&action_text).ok_or_else(|| {
                let accepted = HotkeyAction::ALL
                    .iter()
                    .map(|action| action.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.error(
                    item.span,
                    &field_path(&path, "action"),
                    format!("expected one of {accepted}, found \"{action_text}\""),
                )
            })?;
            let direction = self.optional_string(fields, "direction", &path)?;
            let space_id = self.optional_string(fields, "spaceId", &path)?;
            let space_index = self.optional_index(fields, "index", &path)?;
            let display_id = self.optional_string(fields, "displayId", &path)?;
            let follow = self.optional_bool(fields, "follow", &path)?;
            let command = HotkeyCommand::from_parts(
                action,
                direction.as_deref(),
                space_id.as_deref(),
                space_index,
                display_id.as_deref(),
                follow,
            )
            .map_err(|error| self.error(item.span, &path, error.to_string()))?;
            if let Some(earlier) = positions_by_chord.insert(chord, index) {
                return Err(self.error(
                    item.span,
                    &field_path(&path, "chord"),
                    format!(
                        "found \"{chord}\", already bound at keys[{earlier}]; each chord can appear once"
                    ),
                ));
            }
            bindings.push(KeyBinding { chord, command });
        }
        Ok(bindings)
    }

    fn required_string(
        &self,
        item: &ConfigValue,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<String, ConfigError> {
        let Some(value) = Self::field(entries, name) else {
            return Err(self.error(
                item.span,
                &field_path(parent, name),
                "is missing, expected a string",
            ));
        };
        self.string(value, &field_path(parent, name))
    }

    fn optional_string(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<String>, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.string(value, &field_path(parent, name)).map(Some),
            None => Ok(None),
        }
    }

    fn optional_bool(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<bool>, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.bool(value, &field_path(parent, name)).map(Some),
            None => Ok(None),
        }
    }

    fn optional_index(
        &self,
        entries: &[ObjectEntry],
        name: &str,
        parent: &str,
    ) -> Result<Option<usize>, ConfigError> {
        let Some(value) = Self::field(entries, name) else {
            return Ok(None);
        };
        let path = field_path(parent, name);
        let number = self.whole_number(value, &path)?;
        let index = usize::try_from(number)
            .ok()
            .filter(|index| *index > 0)
            .ok_or_else(|| {
                self.value_error(
                    value,
                    &path,
                    format!("expected an integer of 1 or greater, found {number}"),
                )
            })?;
        Ok(Some(index))
    }

    fn window_rules(&self, entries: &[ObjectEntry]) -> Result<RuleSet, ConfigError> {
        let mut rule_set = RuleSet::default();
        let Some(value) = Self::field(entries, "windowRules") else {
            return Ok(rule_set);
        };
        let path = "windowRules";
        let fields = self.object(value, path)?;
        for entry in fields {
            if !WINDOW_RULE_FIELDS.contains(&entry.key.as_str()) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        if let Some(value) = Self::field(fields, "enabled") {
            rule_set.enabled = self.bool(value, &field_path(path, "enabled"))?;
        }
        if let Some(value) = Self::field(fields, "adoptExisting") {
            rule_set.adopt_existing = self.bool(value, &field_path(path, "adoptExisting"))?;
        }
        if let Some(value) = Self::field(fields, "rules") {
            let rules_path = field_path(path, "rules");
            let items = self.array(value, &rules_path)?;
            let mut names: HashMap<String, usize> = HashMap::new();
            rule_set.rules = items
                .iter()
                .enumerate()
                .map(|(offset, item)| {
                    self.window_rule(item, &index_path(&rules_path, offset + 1), &mut names)
                })
                .collect::<Result<Vec<_>, _>>()?;
        }
        Ok(rule_set)
    }

    fn window_rule(
        &self,
        value: &ConfigValue,
        path: &str,
        names: &mut HashMap<String, usize>,
    ) -> Result<WindowRule, ConfigError> {
        let fields = self.object(value, path)?;
        for entry in fields {
            if !WINDOW_RULE_ITEM_FIELDS.contains(&entry.key.as_str()) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let name = match Self::field(fields, "name") {
            Some(value) => {
                let name_path = field_path(path, "name");
                let name = self.string(value, &name_path)?;
                if name.trim().is_empty() {
                    return Err(self.value_error(
                        value,
                        &name_path,
                        "must be a non-empty string when present",
                    ));
                }
                name
            }
            None => String::new(),
        };
        if !name.is_empty() {
            let index = path
                .rsplit('[')
                .next()
                .and_then(|rest| rest.trim_end_matches(']').parse::<usize>().ok())
                .unwrap_or(0);
            if let Some(earlier) = names.insert(name.clone(), index) {
                return Err(self.error(
                    Self::field(fields, "name").and_then(|value| value.span),
                    &field_path(path, "name"),
                    format!(
                        "found \"{name}\", already used at windowRules.rules[{earlier}]; each rule name must be unique"
                    ),
                ));
            }
        }
        let Some(match_value) = Self::field(fields, "match") else {
            return Err(self.error(
                value.span,
                &field_path(path, "match"),
                "is missing, expected an object",
            ));
        };
        let Some(action_value) = Self::field(fields, "action") else {
            return Err(self.error(
                value.span,
                &field_path(path, "action"),
                "is missing, expected an object",
            ));
        };
        Ok(WindowRule {
            name: (!name.is_empty()).then_some(name),
            matches: self.rule_match(match_value, &field_path(path, "match"))?,
            action: self.rule_action(action_value, &field_path(path, "action"))?,
        })
    }

    fn rule_match(&self, value: &ConfigValue, path: &str) -> Result<RuleMatch, ConfigError> {
        let fields = self.object(value, path)?;
        for entry in fields {
            if !RULE_MATCH_FIELDS.contains(&entry.key.as_str()) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let string = |name: &str| self.optional_string(fields, name, path);
        let title_regex = match Self::field(fields, "titleRegex") {
            Some(value) => {
                let regex_path = field_path(path, "titleRegex");
                let text = self.string(value, &regex_path)?;
                Some(
                    TitlePattern::new(&text)
                        .map_err(|error| self.value_error(value, &regex_path, error.to_string()))?,
                )
            }
            None => None,
        };
        let rule_match = RuleMatch {
            bundle_id: string("bundleId")?,
            app_name: string("appName")?,
            title: string("title")?,
            title_regex,
            subrole: string("subrole")?,
            first_window_of_app: self.optional_bool(fields, "firstWindowOfApp", path)?,
            fullscreen: self.optional_bool(fields, "fullscreen", path)?,
            minimized: self.optional_bool(fields, "minimized", path)?,
        };
        if rule_match.is_empty() {
            return Err(self.value_error(value, path, "must contain at least one match key"));
        }
        Ok(rule_match)
    }

    fn rule_action(&self, value: &ConfigValue, path: &str) -> Result<RuleAction, ConfigError> {
        let fields = self.object(value, path)?;
        for entry in fields {
            if !RULE_ACTION_FIELDS.contains(&entry.key.as_str()) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let ignore = self.rule_action_flag(fields, "ignore", path)?;
        let floating = self.rule_action_flag(fields, "floating", path)?;
        let space = match Self::field(fields, "space") {
            Some(value) => Some(self.rule_space_target(value, &field_path(path, "space"))?),
            None => None,
        };
        let slot = match Self::field(fields, "slot") {
            Some(value) => Some(self.rule_slot(value, &field_path(path, "slot"))?),
            None => None,
        };
        // `follow` is only meaningful with `space`; its presence is the fact,
        // so `follow = false` without a space is just as invalid.
        let follow = match Self::field(fields, "follow") {
            Some(value) => Some(self.bool(value, &field_path(path, "follow"))?),
            None => None,
        };

        if ignore.is_some() {
            if floating.is_some() || space.is_some() || slot.is_some() || follow.is_some() {
                return Err(self.value_error(
                    value,
                    path,
                    "ignore is exclusive; it cannot be combined with another action field",
                ));
            }
            return Ok(RuleAction::Ignore);
        }
        if floating.is_some() && slot.is_some() {
            return Err(self.value_error(
                value,
                path,
                "slot cannot be combined with floating; a floating window has no chain slot",
            ));
        }
        if follow.is_some() && space.is_none() {
            return Err(self.value_error(
                value,
                path,
                "follow requires space; it selects the Space to switch to",
            ));
        }
        let follow = follow.unwrap_or(false);
        match (space, slot) {
            (None, None) if floating.is_some() => Ok(RuleAction::Floating),
            (None, None) => Err(self.value_error(
                value,
                path,
                "must contain at least one of space, slot, floating, or ignore",
            )),
            (None, Some(index)) => Ok(RuleAction::Slot { index }),
            (Some(target), Some(slot)) => Ok(RuleAction::SpaceAtSlot {
                target,
                slot,
                follow,
            }),
            (Some(target), None) => Ok(RuleAction::Space {
                target,
                follow,
                floating: floating.is_some(),
            }),
        }
    }

    /// `space` names its target either by the stable macOS Space id or by the
    /// display's 1-based ordinal; exactly one is allowed.
    fn rule_space_target(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<RuleSpaceTarget, ConfigError> {
        let fields = self.object(value, path)?;
        for entry in fields {
            if !RULE_SPACE_FIELDS.contains(&entry.key.as_str()) {
                return Err(self.key_error(entry, &field_path(path, &entry.key), "unknown field"));
            }
        }
        let id = Self::field(fields, "id");
        let index = Self::field(fields, "index");
        match (id, index) {
            (Some(_), Some(_)) => Err(self.value_error(
                value,
                path,
                "id and index are mutually exclusive; write exactly one",
            )),
            (None, None) => {
                Err(self.value_error(value, path, "must contain exactly one of id or index"))
            }
            (Some(id), None) => {
                let id_path = field_path(path, "id");
                let raw = match &id.kind {
                    ValueKind::String(text) => text.trim().to_owned(),
                    ValueKind::Number(_) => self.whole_number(id, &id_path)?.to_string(),
                    _ => {
                        return Err(self.value_error(
                            id,
                            &id_path,
                            format!(
                                "expected a Space id string or whole number, found {}",
                                id.type_name()
                            ),
                        ));
                    }
                };
                let space = raw.parse::<u64>().map_err(|_| {
                    self.value_error(
                        id,
                        &id_path,
                        format!("expected a numeric Space id, found {raw:?}"),
                    )
                })?;
                if space == 0 {
                    return Err(self.value_error(id, &id_path, "Space ids start at 1"));
                }
                Ok(RuleSpaceTarget::Id(SpaceId(space)))
            }
            (None, Some(index)) => {
                let index_path = field_path(path, "index");
                let index = self.rule_positive_index(index, &index_path)?;
                Ok(RuleSpaceTarget::Index(index))
            }
        }
    }

    fn rule_slot(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<std::num::NonZeroUsize, ConfigError> {
        let index = self.rule_positive_index(value, path)?;
        std::num::NonZeroUsize::new(index)
            .ok_or_else(|| self.value_error(value, path, "expected a 1-based index"))
    }

    /// `slot` and `space.index` are 1-based ordinals (spec Q3/Q4).
    fn rule_positive_index(&self, value: &ConfigValue, path: &str) -> Result<usize, ConfigError> {
        let index = self.whole_number(value, path)?;
        if index < 1 {
            return Err(self.value_error(
                value,
                path,
                format!("expected a 1-based index, found {index}"),
            ));
        }
        usize::try_from(index)
            .map_err(|_| self.value_error(value, path, "index is too large for this platform"))
    }

    /// `true` is the only meaningful value for these flags; accepting `false`
    /// would let a rule declare an action that does nothing.
    fn rule_action_flag(
        &self,
        fields: &[ObjectEntry],
        name: &str,
        path: &str,
    ) -> Result<Option<()>, ConfigError> {
        let Some(value) = Self::field(fields, name) else {
            return Ok(None);
        };
        let flag_path = field_path(path, name);
        if !self.bool(value, &flag_path)? {
            return Err(self.value_error(value, &flag_path, "must be true when present"));
        }
        Ok(Some(()))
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
