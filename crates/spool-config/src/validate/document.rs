use crate::ConfigError;
use crate::ConfigWarning;
use crate::parse::ConfigDocument;
use crate::value::ConfigValue;
use spool_domain::LayoutConfig;
use std::cell::RefCell;

pub(super) const SUPPORTED_SCHEMA_VERSION: i64 = 1;

pub(crate) fn validate_document(
    root: &ConfigValue,
    source_name: &str,
) -> Result<ConfigDocument, ConfigError> {
    let validator = Validator {
        source_name,
        warnings: RefCell::new(Vec::new()),
    };
    let entries = validator.root_object(root)?;
    validator.warn_unknown_keys(entries, "", &TOP_LEVEL_FIELDS);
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
    let standin_fade_out_duration_ms = match Validator::field(entries, "standInFadeOutDurationMs") {
        Some(value) => validator.standin_fade_out_duration_ms(value)?,
        None => built_in.standin_fade_out_duration_ms,
    };
    let focus_ring = match Validator::field(entries, "focusRing") {
        Some(value) => validator.focus_ring(value, "focusRing", built_in.focus_ring)?,
        None => built_in.focus_ring,
    };
    let toast = match Validator::field(entries, "toast") {
        Some(value) => validator.toast(value, "toast", built_in.toast)?,
        None => built_in.toast,
    };
    let key_bindings = validator.key_bindings(entries)?;
    let rule_set = validator.window_rules(entries)?;

    let mut warnings = validator.warnings.into_inner();
    warnings.sort_by_key(ConfigWarning::sort_key);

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
            standin_fade_out_duration_ms,
            focus_ring,
            toast,
            key_bindings,
        },
        rule_set,
        warnings,
    })
}

/// Every top-level key this build reads; anything else only warns.
const TOP_LEVEL_FIELDS: [&str; 24] = [
    "schemaVersion",
    "spacePadding",
    "containerPadding",
    "loopHz",
    "floatingMoveStep",
    "offscreenCorner",
    "snapshotRefreshIntervalMs",
    "minContainerSize",
    "windowCornerRadius",
    "focusWrapping",
    "backdrop",
    "focusRing",
    "toast",
    "standinControls",
    "ratioPresets",
    "ratioStep",
    "windowFrameAnimation",
    "layoutTransitionAnimation",
    "layoutTransitionDurationMs",
    "spaceSwitchAnimation",
    "spaceStretchDurationMs",
    "standInFadeOutDurationMs",
    "keys",
    "windowRules",
];

pub(super) struct Validator<'a> {
    pub(super) source_name: &'a str,
    /// Unknown keys met so far, in document order.
    pub(super) warnings: RefCell<Vec<ConfigWarning>>,
}
