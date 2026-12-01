use super::document::Validator;
use crate::ConfigError;
use crate::value::{ConfigValue, ObjectEntry, ValueKind, field_path, index_path};
use spool_domain::{
    RuleAction, RuleMatch, RuleSet, RuleSpaceTarget, SpaceId, TitlePattern, WindowRule,
};
use std::collections::HashMap;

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

impl Validator<'_> {
    pub(super) fn window_rules(&self, entries: &[ObjectEntry]) -> Result<RuleSet, ConfigError> {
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

    pub(super) fn window_rule(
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

    pub(super) fn rule_match(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<RuleMatch, ConfigError> {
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

    pub(super) fn rule_action(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<RuleAction, ConfigError> {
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
    pub(super) fn rule_space_target(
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

    pub(super) fn rule_slot(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<std::num::NonZeroUsize, ConfigError> {
        let index = self.rule_positive_index(value, path)?;
        std::num::NonZeroUsize::new(index)
            .ok_or_else(|| self.value_error(value, path, "expected a 1-based index"))
    }

    /// `slot` and `space.index` are 1-based ordinals (spec Q3/Q4).
    pub(super) fn rule_positive_index(
        &self,
        value: &ConfigValue,
        path: &str,
    ) -> Result<usize, ConfigError> {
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
    pub(super) fn rule_action_flag(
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
