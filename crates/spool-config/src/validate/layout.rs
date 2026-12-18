use super::document::Validator;
use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, ValueKind, field_path, index_path};
use spool_domain::{
    BackdropColor, BackdropConfig, BackdropStateConfig, FOCUS_RING_PULSE_COUNT_MAX,
    FocusRingConfig, FocusWrapping, LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutPadding,
    OffscreenCorner, PresentationColor, RATIO_SHARE_MAX, RATIO_SHARE_MIN,
    SPACE_STRETCH_DURATION_MAX_MS, STANDIN_FADE_OUT_DURATION_MAX_MS, Size, SpaceSwitchAnimation,
};

impl Validator<'_> {
    pub(super) fn padding(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: LayoutPadding,
    ) -> Result<LayoutPadding, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(entries, path, &["top", "bottom", "left", "right"]);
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

    pub(super) fn size(&self, value: &ConfigValue, path: &str) -> Result<Size, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(entries, path, &["width", "height"]);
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

    pub(super) fn focus_wrapping(&self, value: &ConfigValue) -> Result<FocusWrapping, ConfigError> {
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

    pub(super) fn offscreen_corner(
        &self,
        value: &ConfigValue,
    ) -> Result<OffscreenCorner, ConfigError> {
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

    pub(super) fn backdrop(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: &BackdropConfig,
    ) -> Result<BackdropConfig, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(
            entries,
            path,
            &[
                "enabled",
                "dragSource",
                "dragTarget",
                "dragTargetActive",
                "splitResize",
                "maximized",
            ],
        );
        let enabled = match Self::field(entries, "enabled") {
            Some(value) => self.bool(value, &field_path(path, "enabled"))?,
            None => built_in.enabled,
        };
        Ok(BackdropConfig {
            enabled,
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

    pub(super) fn backdrop_state(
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
        self.warn_unknown_keys(state, &path, &["background", "border"]);
        Ok(BackdropStateConfig {
            background: self.backdrop_color(state, "background", &path, built_in.background)?,
            border: self.backdrop_color(state, "border", &path, built_in.border)?,
        })
    }

    pub(super) fn backdrop_color(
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

    /// An optional non-negative number field, falling back to the built-in
    /// value when the document omits it.
    fn number_field(
        &self,
        entries: &[ObjectEntry],
        path: &str,
        name: &str,
        built_in: f64,
    ) -> Result<f64, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.non_negative_number(value, &field_path(path, name)),
            None => Ok(built_in),
        }
    }

    /// An optional whole-number count, falling back to the built-in value when
    /// the document omits it.
    fn count_field(
        &self,
        entries: &[ObjectEntry],
        path: &str,
        name: &str,
        built_in: u32,
    ) -> Result<u32, ConfigError> {
        match Self::field(entries, name) {
            Some(value) => self.non_negative_whole_number(value, &field_path(path, name)),
            None => Ok(built_in),
        }
    }

    /// `focusRing = { enabled, color, durationMs, strokeWidth, outset,
    /// glowRadius, glowOpacity, pulseCount }`. `color` takes the backdrop's
    /// semantic names and hex forms, minus `"none"` (use `enabled = false` to
    /// hide the ring). The five new values keep their built-in defaults, so a
    /// document that only writes the three old fields still parses.
    pub(super) fn focus_ring(
        &self,
        value: &ConfigValue,
        path: &str,
        built_in: FocusRingConfig,
    ) -> Result<FocusRingConfig, ConfigError> {
        let entries = self.object(value, path)?;
        self.warn_unknown_keys(
            entries,
            path,
            &[
                "enabled",
                "color",
                "durationMs",
                "strokeWidth",
                "outset",
                "glowRadius",
                "glowOpacity",
                "pulseCount",
            ],
        );
        let color_path = field_path(path, "color");
        let glow_path = field_path(path, "glowOpacity");
        let color = match Self::field(entries, "color") {
            Some(value) => {
                let text = self.string(value, &color_path)?;
                parse_backdrop_color(&text)
                    .filter(|color| !color.is_none())
                    .ok_or_else(|| {
                        self.value_error(
                            value,
                            &color_path,
                            format!(
                                "expected \"white\", \"label\", \"accent\", #RRGGBB or #RRGGBBAA, found \"{text}\""
                            ),
                        )
                    })?
            }
            None => built_in.color,
        };
        Ok(FocusRingConfig {
            enabled: match Self::field(entries, "enabled") {
                Some(value) => self.bool(value, &field_path(path, "enabled"))?,
                None => built_in.enabled,
            },
            color,
            duration_ms: self.count_field(entries, path, "durationMs", built_in.duration_ms)?,
            stroke_width: self.number_field(entries, path, "strokeWidth", built_in.stroke_width)?,
            outset: self.number_field(entries, path, "outset", built_in.outset)?,
            glow_radius: self.number_field(entries, path, "glowRadius", built_in.glow_radius)?,
            // Not `number_field`: the halo's opacity is a ratio, not a
            // length, so it is refused outside 0..=1 instead of clamped.
            glow_opacity: match Self::field(entries, "glowOpacity") {
                Some(value) => self.unit_interval_number(value, &glow_path)?,
                None => built_in.glow_opacity,
            },
            pulse_count: self.pulse_count(entries, path, built_in.pulse_count)?,
        })
    }

    /// `pulseCount`, bounded to `0..=FOCUS_RING_PULSE_COUNT_MAX`: each pulse is
    /// two keyframes the platform builds per focus change, so a typo must be
    /// refused, not clamped.
    fn pulse_count(
        &self,
        entries: &[ObjectEntry],
        path: &str,
        built_in: u32,
    ) -> Result<u32, ConfigError> {
        let Some(value) = Self::field(entries, "pulseCount") else {
            return Ok(built_in);
        };
        let count = self.non_negative_whole_number(value, &field_path(path, "pulseCount"))?;
        if count > FOCUS_RING_PULSE_COUNT_MAX {
            return Err(self.value_error(
                value,
                &field_path(path, "pulseCount"),
                format!(
                    "expected a whole number between 0 and {FOCUS_RING_PULSE_COUNT_MAX}, found {count}"
                ),
            ));
        }
        Ok(count)
    }

    pub(super) fn ratio_presets(&self, value: &ConfigValue) -> Result<Vec<f64>, ConfigError> {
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

    pub(super) fn ratio_step(&self, value: &ConfigValue) -> Result<f64, ConfigError> {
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

    pub(super) fn space_switch_animation(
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

    pub(super) fn space_stretch_duration_ms(
        &self,
        value: &ConfigValue,
    ) -> Result<u32, ConfigError> {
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

    pub(super) fn standin_fade_out_duration_ms(
        &self,
        value: &ConfigValue,
    ) -> Result<u32, ConfigError> {
        let path = "standInFadeOutDurationMs";
        let number = self.whole_number(value, path)?;
        if number < 0 || number > STANDIN_FADE_OUT_DURATION_MAX_MS as i64 {
            return Err(self.value_error(
                value,
                path,
                format!(
                    "expected an integer from 0 through {}, found {number}",
                    STANDIN_FADE_OUT_DURATION_MAX_MS
                ),
            ));
        }
        Ok(number as u32)
    }

    pub(super) fn layout_transition_duration_ms(
        &self,
        value: &ConfigValue,
    ) -> Result<u32, ConfigError> {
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

    pub(super) fn loop_hz(&self, value: &ConfigValue) -> Result<u32, ConfigError> {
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
}

pub(super) fn parse_backdrop_color(text: &str) -> Option<BackdropColor> {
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
