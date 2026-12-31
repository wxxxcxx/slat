use super::document::Validator;
use crate::ConfigError;
use crate::value::{ObjectEntry, field_path, index_path};
use slat_platform_api::legacy::{HotkeyAction, HotkeyCommand, KeyBinding, KeyChord};
use std::collections::HashMap;

const KEY_FIELDS: [&str; 8] = [
    "chord",
    "action",
    "direction",
    "spaceId",
    "index",
    "displayId",
    "follow",
    "wrap",
];

impl Validator<'_> {
    pub(super) fn key_bindings(
        &self,
        entries: &[ObjectEntry],
    ) -> Result<Vec<KeyBinding>, ConfigError> {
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
            self.warn_unknown_keys(fields, &path, &KEY_FIELDS);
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
            let wrap = self.optional_bool(fields, "wrap", &path)?;
            let command = HotkeyCommand::from_parts_with_wrap(
                action,
                direction.as_deref(),
                space_id.as_deref(),
                space_index,
                display_id.as_deref(),
                follow,
                wrap,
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
}
