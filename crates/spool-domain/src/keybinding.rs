//! Pure hotkey values and parsing shared by configuration and the event adapter.

use crate::{
    DisplayId, DisplayTarget, FocusCommand, FocusDirection, LayoutRatioAction, SpaceId, SpaceStep,
    SpaceTarget,
};
use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const COMMAND: Self = Self(1 << 0);
    pub const OPTION: Self = Self(1 << 1);
    pub const CONTROL: Self = Self(1 << 2);
    pub const SHIFT: Self = Self(1 << 3);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for KeyModifiers {
    type Output = Self;

    fn bitor(mut self, rhs: Self) -> Self::Output {
        self.insert(rhs);
        self
    }
}

impl fmt::Display for KeyModifiers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = Vec::new();
        if self.contains(Self::CONTROL) {
            names.push("ctrl");
        }
        if self.contains(Self::OPTION) {
            names.push("alt");
        }
        if self.contains(Self::SHIFT) {
            names.push("shift");
        }
        if self.contains(Self::COMMAND) {
            names.push("cmd");
        }
        formatter.write_str(&names.join("+"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub modifiers: KeyModifiers,
    pub key_code: u16,
    pub key_name: &'static str,
}

impl KeyChord {
    pub fn parse(value: &str) -> Result<Self, KeyChordError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(KeyChordError::EmptyChord);
        }

        let tokens: Vec<&str> = trimmed
            .split('+')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        let Some((key_token, modifier_tokens)) = tokens.split_last() else {
            return Err(KeyChordError::EmptyChord);
        };

        let mut modifiers = KeyModifiers::empty();
        for token in modifier_tokens {
            let modifier = modifier_for(&token.to_ascii_lowercase())
                .ok_or_else(|| KeyChordError::UnknownModifier((*token).to_owned()))?;
            if modifiers.contains(modifier) {
                return Err(KeyChordError::DuplicateModifier((*token).to_owned()));
            }
            modifiers.insert(modifier);
        }

        let lowered_key = key_token.to_ascii_lowercase();
        if modifier_for(&lowered_key).is_some() {
            return Err(KeyChordError::NoKey);
        }
        let (key_name, key_code) = key_for(&lowered_key)
            .ok_or_else(|| KeyChordError::UnknownKey((*key_token).to_owned()))?;
        Ok(Self {
            modifiers,
            key_code,
            key_name,
        })
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let modifiers = self.modifiers.to_string();
        if modifiers.is_empty() {
            formatter.write_str(self.key_name)
        } else {
            write!(formatter, "{modifiers}+{}", self.key_name)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyChordError {
    EmptyChord,
    UnknownModifier(String),
    UnknownKey(String),
    NoKey,
    DuplicateModifier(String),
}

impl fmt::Display for KeyChordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChord => formatter.write_str("empty key chord"),
            Self::UnknownModifier(token) => write!(
                formatter,
                "unknown modifier '{token}' (expected cmd, alt, ctrl, or shift)"
            ),
            Self::UnknownKey(token) => write!(formatter, "unknown key '{token}'"),
            Self::NoKey => formatter.write_str("key chord has modifiers but no key"),
            Self::DuplicateModifier(token) => write!(formatter, "duplicate modifier '{token}'"),
        }
    }
}

impl std::error::Error for KeyChordError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    Reconcile,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    FocusNext,
    FocusPrev,
    FocusFirst,
    FocusLast,
    InsertFirst,
    InsertLast,
    ToggleTiling,
    FocusFloating,
    FocusTiling,
    FocusOtherLayer,
    ToggleWindowLayer,
    Quit,
    Swap,
    SwitchSpace,
    MoveContainerToSpace,
    FocusDisplay,
    MoveContainerToDisplay,
    Maximize,
    LayoutRatioCycle,
    LayoutRatioGrow,
    LayoutRatioShrink,
}

impl HotkeyAction {
    pub const ALL: [Self; 26] = [
        Self::Reconcile,
        Self::FocusLeft,
        Self::FocusRight,
        Self::FocusUp,
        Self::FocusDown,
        Self::FocusNext,
        Self::FocusPrev,
        Self::FocusFirst,
        Self::FocusLast,
        Self::InsertFirst,
        Self::InsertLast,
        Self::ToggleTiling,
        Self::FocusFloating,
        Self::FocusTiling,
        Self::FocusOtherLayer,
        Self::ToggleWindowLayer,
        Self::Quit,
        Self::Swap,
        Self::SwitchSpace,
        Self::MoveContainerToSpace,
        Self::FocusDisplay,
        Self::MoveContainerToDisplay,
        Self::Maximize,
        Self::LayoutRatioCycle,
        Self::LayoutRatioGrow,
        Self::LayoutRatioShrink,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reconcile" => Some(Self::Reconcile),
            "focusLeft" => Some(Self::FocusLeft),
            "focusRight" => Some(Self::FocusRight),
            "focusUp" => Some(Self::FocusUp),
            "focusDown" => Some(Self::FocusDown),
            "focusNext" => Some(Self::FocusNext),
            "focusPrev" => Some(Self::FocusPrev),
            "focusFirst" => Some(Self::FocusFirst),
            "focusLast" => Some(Self::FocusLast),
            "insertFirst" => Some(Self::InsertFirst),
            "insertLast" => Some(Self::InsertLast),
            "toggleTiling" => Some(Self::ToggleTiling),
            "focusFloating" => Some(Self::FocusFloating),
            "focusTiling" => Some(Self::FocusTiling),
            "focusOtherLayer" => Some(Self::FocusOtherLayer),
            "toggleWindowLayer" => Some(Self::ToggleWindowLayer),
            "quit" => Some(Self::Quit),
            "swap" => Some(Self::Swap),
            "switchSpace" => Some(Self::SwitchSpace),
            "moveContainerToSpace" => Some(Self::MoveContainerToSpace),
            "focusDisplay" => Some(Self::FocusDisplay),
            "moveContainerToDisplay" => Some(Self::MoveContainerToDisplay),
            "maximize" => Some(Self::Maximize),
            "layoutRatioCycle" => Some(Self::LayoutRatioCycle),
            "layoutRatioGrow" => Some(Self::LayoutRatioGrow),
            "layoutRatioShrink" => Some(Self::LayoutRatioShrink),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reconcile => "reconcile",
            Self::FocusLeft => "focusLeft",
            Self::FocusRight => "focusRight",
            Self::FocusUp => "focusUp",
            Self::FocusDown => "focusDown",
            Self::FocusNext => "focusNext",
            Self::FocusPrev => "focusPrev",
            Self::FocusFirst => "focusFirst",
            Self::FocusLast => "focusLast",
            Self::InsertFirst => "insertFirst",
            Self::InsertLast => "insertLast",
            Self::ToggleTiling => "toggleTiling",
            Self::FocusFloating => "focusFloating",
            Self::FocusTiling => "focusTiling",
            Self::FocusOtherLayer => "focusOtherLayer",
            Self::ToggleWindowLayer => "toggleWindowLayer",
            Self::Quit => "quit",
            Self::Swap => "swap",
            Self::SwitchSpace => "switchSpace",
            Self::MoveContainerToSpace => "moveContainerToSpace",
            Self::FocusDisplay => "focusDisplay",
            Self::MoveContainerToDisplay => "moveContainerToDisplay",
            Self::Maximize => "maximize",
            Self::LayoutRatioCycle => "layoutRatioCycle",
            Self::LayoutRatioGrow => "layoutRatioGrow",
            Self::LayoutRatioShrink => "layoutRatioShrink",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyCommand {
    Reconcile,
    Focus(FocusCommand),
    ToggleTiling,
    ToggleWindowLayer,
    Quit,
    Swap(FocusDirection),
    SwitchSpace(SpaceTarget),
    MoveContainerToSpace { target: SpaceTarget, follow: bool },
    FocusDisplay(DisplayTarget),
    MoveContainerToDisplay { target: DisplayTarget, follow: bool },
    InsertFirst,
    InsertLast,
    Maximize,
    LayoutRatio(LayoutRatioAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyCommandError(pub String);

impl fmt::Display for HotkeyCommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for HotkeyCommandError {}

impl HotkeyCommand {
    pub fn from_parts(
        action: HotkeyAction,
        direction: Option<&str>,
        space_id: Option<&str>,
        index: Option<usize>,
        display_id: Option<&str>,
        follow: Option<bool>,
    ) -> Result<Self, HotkeyCommandError> {
        let has_direction = direction.is_some();
        let has_space_id = space_id.is_some();
        let has_index = index.is_some();
        let has_display_id = display_id.is_some();
        let has_follow = follow.is_some();
        let command = match action {
            HotkeyAction::Reconcile => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Reconcile
            }
            HotkeyAction::FocusLeft => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Left)
            }
            HotkeyAction::FocusRight => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Right)
            }
            HotkeyAction::FocusUp => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Up)
            }
            HotkeyAction::FocusDown => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Down)
            }
            HotkeyAction::FocusNext => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Next)
            }
            HotkeyAction::FocusPrev => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Prev)
            }
            HotkeyAction::FocusFirst => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::First)
            }
            HotkeyAction::FocusLast => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Last)
            }
            HotkeyAction::InsertFirst => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::InsertFirst
            }
            HotkeyAction::InsertLast => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::InsertLast
            }
            HotkeyAction::ToggleTiling => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::ToggleTiling
            }
            HotkeyAction::FocusFloating => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Floating)
            }
            HotkeyAction::FocusTiling => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::Tiling)
            }
            HotkeyAction::FocusOtherLayer => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Focus(FocusCommand::ToggleLayer)
            }
            HotkeyAction::ToggleWindowLayer => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::ToggleWindowLayer
            }
            HotkeyAction::Quit => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Quit
            }
            HotkeyAction::Swap => {
                reject_target_kinds(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                let direction = direction.and_then(tree_direction).ok_or_else(|| {
                    command_error(action, "requires direction left|right|up|down")
                })?;
                Self::Swap(direction)
            }
            HotkeyAction::SwitchSpace => {
                if has_display_id || has_follow {
                    return Err(command_error(
                        action,
                        "accepts only direction, spaceId, or index",
                    ));
                }
                let target = space_target(action, direction, space_id, index)?;
                Self::SwitchSpace(target)
            }
            HotkeyAction::MoveContainerToSpace => {
                if has_display_id {
                    return Err(command_error(action, "does not accept displayId"));
                }
                let target = space_target(action, direction, space_id, index)?;
                Self::MoveContainerToSpace {
                    target,
                    follow: follow.unwrap_or(false),
                }
            }
            HotkeyAction::FocusDisplay => {
                if has_space_id || has_index || has_follow {
                    return Err(command_error(action, "accepts only direction or displayId"));
                }
                let target = display_target(action, direction, display_id)?;
                Self::FocusDisplay(target)
            }
            HotkeyAction::MoveContainerToDisplay => {
                if has_space_id || has_index {
                    return Err(command_error(action, "does not accept spaceId or index"));
                }
                let target = display_target(action, direction, display_id)?;
                Self::MoveContainerToDisplay {
                    target,
                    follow: follow.unwrap_or(false),
                }
            }
            HotkeyAction::Maximize => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::Maximize
            }
            HotkeyAction::LayoutRatioCycle => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Cycle)
            }
            HotkeyAction::LayoutRatioGrow => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Grow)
            }
            HotkeyAction::LayoutRatioShrink => {
                reject_extra(
                    action,
                    has_direction,
                    has_space_id,
                    has_index,
                    has_display_id,
                    has_follow,
                )?;
                Self::LayoutRatio(LayoutRatioAction::Shrink)
            }
        };
        Ok(command)
    }

    pub const fn action(&self) -> HotkeyAction {
        match self {
            Self::Reconcile => HotkeyAction::Reconcile,
            Self::Focus(FocusCommand::Left) => HotkeyAction::FocusLeft,
            Self::Focus(FocusCommand::Right) => HotkeyAction::FocusRight,
            Self::Focus(FocusCommand::Up) => HotkeyAction::FocusUp,
            Self::Focus(FocusCommand::Down) => HotkeyAction::FocusDown,
            Self::Focus(FocusCommand::Next) => HotkeyAction::FocusNext,
            Self::Focus(FocusCommand::Prev) => HotkeyAction::FocusPrev,
            Self::Focus(FocusCommand::First) => HotkeyAction::FocusFirst,
            Self::Focus(FocusCommand::Last) => HotkeyAction::FocusLast,
            Self::Focus(FocusCommand::Floating) => HotkeyAction::FocusFloating,
            Self::Focus(FocusCommand::Tiling) => HotkeyAction::FocusTiling,
            Self::Focus(FocusCommand::ToggleLayer) => HotkeyAction::FocusOtherLayer,
            Self::ToggleTiling => HotkeyAction::ToggleTiling,
            Self::ToggleWindowLayer => HotkeyAction::ToggleWindowLayer,
            Self::Quit => HotkeyAction::Quit,
            Self::Swap(_) => HotkeyAction::Swap,
            Self::SwitchSpace(_) => HotkeyAction::SwitchSpace,
            Self::MoveContainerToSpace { .. } => HotkeyAction::MoveContainerToSpace,
            Self::FocusDisplay(_) => HotkeyAction::FocusDisplay,
            Self::MoveContainerToDisplay { .. } => HotkeyAction::MoveContainerToDisplay,
            Self::InsertFirst => HotkeyAction::InsertFirst,
            Self::InsertLast => HotkeyAction::InsertLast,
            Self::Maximize => HotkeyAction::Maximize,
            Self::LayoutRatio(LayoutRatioAction::Cycle) => HotkeyAction::LayoutRatioCycle,
            Self::LayoutRatio(LayoutRatioAction::Grow) => HotkeyAction::LayoutRatioGrow,
            Self::LayoutRatio(LayoutRatioAction::Shrink) => HotkeyAction::LayoutRatioShrink,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Reconcile => "reconcile".into(),
            Self::Focus(command) => {
                format!("{} direction={}", self.action().as_str(), command.as_str())
            }
            Self::ToggleTiling => "toggleTiling".into(),
            Self::ToggleWindowLayer => "toggleWindowLayer".into(),
            Self::Quit => "quit".into(),
            Self::Swap(direction) => format!("swap direction={}", direction.as_str()),
            Self::SwitchSpace(target) => format!("switchSpace {}", target_summary(target)),
            Self::MoveContainerToSpace { target, follow } => format!(
                "moveContainerToSpace {}{}",
                target_summary(target),
                if *follow { " follow=true" } else { "" }
            ),
            Self::FocusDisplay(target) => {
                format!("focusDisplay {}", display_target_summary(target))
            }
            Self::MoveContainerToDisplay { target, follow } => format!(
                "moveContainerToDisplay {}{}",
                display_target_summary(target),
                if *follow { " follow=true" } else { "" }
            ),
            Self::InsertFirst => "insertFirst".into(),
            Self::InsertLast => "insertLast".into(),
            Self::Maximize => "maximize".into(),
            Self::LayoutRatio(LayoutRatioAction::Cycle) => "layoutRatioCycle".into(),
            Self::LayoutRatio(LayoutRatioAction::Grow) => "layoutRatioGrow".into(),
            Self::LayoutRatio(LayoutRatioAction::Shrink) => "layoutRatioShrink".into(),
        }
    }
}

fn reject_extra(
    action: HotkeyAction,
    has_direction: bool,
    has_space_id: bool,
    has_index: bool,
    has_display_id: bool,
    has_follow: bool,
) -> Result<(), HotkeyCommandError> {
    if has_direction || has_space_id || has_index || has_display_id || has_follow {
        return Err(command_error(action, "does not accept target fields"));
    }
    Ok(())
}

fn reject_target_kinds(
    action: HotkeyAction,
    has_direction: bool,
    has_space_id: bool,
    has_index: bool,
    has_display_id: bool,
    has_follow: bool,
) -> Result<(), HotkeyCommandError> {
    if has_space_id || has_index || has_display_id || has_follow || !has_direction {
        return Err(command_error(
            action,
            "requires exactly one direction and no other fields",
        ));
    }
    Ok(())
}

fn space_target(
    action: HotkeyAction,
    direction: Option<&str>,
    space_id: Option<&str>,
    index: Option<usize>,
) -> Result<SpaceTarget, HotkeyCommandError> {
    match (direction, space_id, index) {
        (Some(direction), None, None) => SpaceStep::parse(direction)
            .map(SpaceTarget::Step)
            .ok_or_else(|| command_error(action, "direction must be next or prev")),
        (None, Some(space_id), None) => space_id
            .parse::<u64>()
            .map(|id| SpaceTarget::Id(SpaceId(id)))
            .map_err(|_| command_error(action, "spaceId must be an unsigned integer")),
        (None, None, Some(index)) if index > 0 => Ok(SpaceTarget::Index(index)),
        (None, None, Some(_)) => Err(command_error(action, "index must be 1 or greater")),
        _ => Err(command_error(
            action,
            "requires exactly one of direction, spaceId, or index",
        )),
    }
}

fn display_target(
    action: HotkeyAction,
    direction: Option<&str>,
    display_id: Option<&str>,
) -> Result<DisplayTarget, HotkeyCommandError> {
    match (direction, display_id) {
        (Some(direction), None) => tree_direction(direction)
            .map(DisplayTarget::Direction)
            .ok_or_else(|| command_error(action, "direction must be left, right, up, or down")),
        (None, Some(display_id)) if !display_id.is_empty() => {
            Ok(DisplayTarget::Id(DisplayId(display_id.into())))
        }
        (None, Some(_)) => Err(command_error(action, "displayId must not be empty")),
        _ => Err(command_error(
            action,
            "requires exactly one of direction or displayId",
        )),
    }
}

fn tree_direction(value: &str) -> Option<FocusDirection> {
    FocusCommand::parse(value).and_then(FocusCommand::direction)
}

fn command_error(action: HotkeyAction, message: &str) -> HotkeyCommandError {
    HotkeyCommandError(format!("action '{}' {message}", action.as_str()))
}

fn target_summary(target: &SpaceTarget) -> String {
    match target {
        SpaceTarget::Step(step) => format!("direction={}", step.as_str()),
        SpaceTarget::Id(space) => format!("spaceId={}", space.0),
        SpaceTarget::Index(index) => format!("index={index}"),
    }
}

fn display_target_summary(target: &DisplayTarget) -> String {
    match target {
        DisplayTarget::Direction(direction) => format!("direction={}", direction.as_str()),
        DisplayTarget::Id(display) => format!("displayId={}", display.0),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub chord: KeyChord,
    pub command: HotkeyCommand,
}

/// An immutable, exact-match table assembled from configured key bindings.
///
/// Configuration order is preserved. A repeated chord keeps its first
/// binding, matching the programmatic-list contract; the config parser still
/// rejects duplicate chords before this table is constructed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindingTable {
    bindings: Vec<KeyBinding>,
}

impl KeyBindingTable {
    pub fn new(bindings: impl IntoIterator<Item = KeyBinding>) -> Self {
        Self {
            bindings: bindings.into_iter().collect(),
        }
    }

    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    pub fn command(&self, modifiers: KeyModifiers, key_code: u16) -> Option<KeyBinding> {
        self.bindings
            .iter()
            .find(|binding| {
                binding.chord.modifiers == modifiers && binding.chord.key_code == key_code
            })
            .cloned()
    }

    pub fn action(&self, modifiers: KeyModifiers, key_code: u16) -> Option<HotkeyAction> {
        self.command(modifiers, key_code)
            .map(|binding| binding.command.action())
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn distinct_chord_count(&self) -> usize {
        let mut chords = Vec::new();
        for binding in &self.bindings {
            if !chords.contains(&(binding.chord.modifiers, binding.chord.key_code)) {
                chords.push((binding.chord.modifiers, binding.chord.key_code));
            }
        }
        chords.len()
    }

    pub fn summary(&self) -> String {
        if self.bindings.is_empty() {
            return "(none)".into();
        }
        self.bindings
            .iter()
            .map(|binding| format!("{} ({})", binding.chord, binding.command.summary()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn modifier_for(name: &str) -> Option<KeyModifiers> {
    match name {
        "cmd" | "command" => Some(KeyModifiers::COMMAND),
        "alt" | "opt" | "option" => Some(KeyModifiers::OPTION),
        "ctrl" | "control" => Some(KeyModifiers::CONTROL),
        "shift" => Some(KeyModifiers::SHIFT),
        _ => None,
    }
}

fn key_for(name: &str) -> Option<(&'static str, u16)> {
    static KEY_TABLE: LazyLock<HashMap<&'static str, (&'static str, u16)>> = LazyLock::new(|| {
        let mut table = HashMap::new();
        for (name, code) in [
            ("a", 0),
            ("s", 1),
            ("d", 2),
            ("f", 3),
            ("h", 4),
            ("g", 5),
            ("z", 6),
            ("x", 7),
            ("c", 8),
            ("v", 9),
            ("b", 11),
            ("q", 12),
            ("w", 13),
            ("e", 14),
            ("r", 15),
            ("y", 16),
            ("t", 17),
            ("1", 18),
            ("2", 19),
            ("3", 20),
            ("4", 21),
            ("6", 22),
            ("5", 23),
            ("equal", 24),
            ("9", 25),
            ("7", 26),
            ("minus", 27),
            ("8", 28),
            ("0", 29),
            ("rightbracket", 30),
            ("o", 31),
            ("u", 32),
            ("leftbracket", 33),
            ("i", 34),
            ("p", 35),
            ("return", 36),
            ("l", 37),
            ("j", 38),
            ("quote", 39),
            ("k", 40),
            ("semicolon", 41),
            ("backslash", 42),
            ("comma", 43),
            ("slash", 44),
            ("n", 45),
            ("m", 46),
            ("period", 47),
            ("tab", 48),
            ("space", 49),
            ("grave", 50),
            ("escape", 53),
            ("left", 123),
            ("right", 124),
            ("down", 125),
            ("up", 126),
            ("home", 115),
            ("end", 119),
        ] {
            table.insert(name, (name, code));
        }
        table
    });

    KEY_TABLE.get(name).copied().or(match name {
        "esc" => Some(("escape", 53)),
        "enter" => Some(("return", 36)),
        "[" => Some(("leftbracket", 33)),
        "]" => Some(("rightbracket", 30)),
        "=" => Some(("equal", 24)),
        "-" => Some(("minus", 27)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        FocusCommand, HotkeyAction, HotkeyCommand, KeyBinding, KeyBindingTable, KeyChord,
        KeyChordError, KeyModifiers, SpaceStep, SpaceTarget,
    };

    #[test]
    fn parses_all_modifier_spellings_and_canonicalizes_order() {
        let chord = KeyChord::parse("cmd+alt+ctrl+shift+h").unwrap();
        assert!(chord.modifiers.contains(KeyModifiers::COMMAND));
        assert!(chord.modifiers.contains(KeyModifiers::OPTION));
        assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
        assert!(chord.modifiers.contains(KeyModifiers::SHIFT));
        assert_eq!(chord.key_code, 4);
        assert_eq!(chord.to_string(), "ctrl+alt+shift+cmd+h");
        assert_eq!(
            KeyChord::parse("command+h").unwrap().modifiers,
            KeyModifiers::COMMAND
        );
        assert_eq!(
            KeyChord::parse("opt+h").unwrap().modifiers,
            KeyModifiers::OPTION
        );
        assert_eq!(
            KeyChord::parse("control+h").unwrap().modifiers,
            KeyModifiers::CONTROL
        );
    }

    #[test]
    fn parses_every_documented_key_name() {
        let names = [
            "a",
            "z",
            "0",
            "9",
            "left",
            "right",
            "up",
            "down",
            "home",
            "end",
            "space",
            "tab",
            "return",
            "escape",
            "minus",
            "equal",
            "comma",
            "period",
            "slash",
            "semicolon",
            "quote",
            "backslash",
            "grave",
            "leftbracket",
            "rightbracket",
        ];
        for name in names {
            assert_eq!(KeyChord::parse(name).unwrap().key_name, name);
        }
        assert_eq!(KeyChord::parse("esc").unwrap().key_name, "escape");
    }

    #[test]
    fn all_letters_digits_arrows_and_punctuation_have_distinct_physical_codes() {
        let letters = "abcdefghijklmnopqrstuvwxyz"
            .chars()
            .map(|letter| letter.to_string())
            .collect::<Vec<_>>();
        let mut letter_codes = letters
            .iter()
            .map(|letter| KeyChord::parse(letter).unwrap().key_code)
            .collect::<Vec<_>>();
        letter_codes.sort_unstable();
        letter_codes.dedup();
        assert_eq!(letter_codes.len(), 26);

        let digits = "0123456789"
            .chars()
            .map(|digit| digit.to_string())
            .collect::<Vec<_>>();
        let mut digit_codes = digits
            .iter()
            .map(|digit| KeyChord::parse(digit).unwrap().key_code)
            .collect::<Vec<_>>();
        digit_codes.sort_unstable();
        digit_codes.dedup();
        assert_eq!(digit_codes.len(), 10);

        assert_eq!(KeyChord::parse("h").unwrap().key_code, 4);
        assert_eq!(KeyChord::parse("space").unwrap().key_code, 49);
        assert_eq!(KeyChord::parse("left").unwrap().key_code, 123);
        assert_eq!(KeyChord::parse("right").unwrap().key_code, 124);
        assert_eq!(KeyChord::parse("down").unwrap().key_code, 125);
        assert_eq!(KeyChord::parse("up").unwrap().key_code, 126);
        assert_eq!(KeyChord::parse("minus").unwrap().key_code, 27);
        assert_eq!(KeyChord::parse("rightbracket").unwrap().key_code, 30);
        assert_eq!(KeyChord::parse("[").unwrap().key_name, "leftbracket");
        assert_eq!(KeyChord::parse("[").unwrap().key_code, 33);
        assert_eq!(KeyChord::parse("]").unwrap().key_name, "rightbracket");
        assert_eq!(KeyChord::parse("]").unwrap().key_code, 30);
        assert_eq!(KeyChord::parse("home").unwrap().key_code, 115);
        assert_eq!(KeyChord::parse("end").unwrap().key_code, 119);
        assert_eq!(KeyChord::parse("grave").unwrap().key_code, 50);
    }

    #[test]
    fn parsing_is_case_insensitive_and_tolerates_redundant_separators() {
        let canonical = KeyChord::parse("cmd+alt+h").unwrap();
        assert_eq!(KeyChord::parse("CMD+ALT+H").unwrap(), canonical);
        assert_eq!(KeyChord::parse("alt+command+h").unwrap(), canonical);
        assert_eq!(
            KeyChord::parse("cmd++h+").unwrap(),
            KeyChord::parse("cmd+h").unwrap()
        );
        assert_eq!(KeyChord::parse(" cmd + alt + h ").unwrap(), canonical);
        assert_eq!(KeyChord::parse(&canonical.to_string()).unwrap(), canonical);
    }

    #[test]
    fn rejects_bad_chords_with_offending_tokens() {
        assert_eq!(KeyChord::parse(""), Err(KeyChordError::EmptyChord));
        assert_eq!(KeyChord::parse("cmd+alt"), Err(KeyChordError::NoKey));
        assert!(matches!(
            KeyChord::parse("hyper+h"),
            Err(KeyChordError::UnknownModifier(token)) if token == "hyper"
        ));
        assert!(matches!(
            KeyChord::parse("cmd+nosuchkey"),
            Err(KeyChordError::UnknownKey(token)) if token == "nosuchkey"
        ));
        assert!(matches!(
            KeyChord::parse("cmd+command+h"),
            Err(KeyChordError::DuplicateModifier(token)) if token == "command"
        ));
    }

    #[test]
    fn ratio_shortcuts_parse_without_target_fields_and_accept_symbol_aliases() {
        for (name, action) in [
            ("layoutRatioCycle", HotkeyAction::LayoutRatioCycle),
            ("layoutRatioGrow", HotkeyAction::LayoutRatioGrow),
            ("layoutRatioShrink", HotkeyAction::LayoutRatioShrink),
        ] {
            assert_eq!(HotkeyAction::parse(name), Some(action));
            let command = HotkeyCommand::from_parts(action, None, None, None, None, None).unwrap();
            assert_eq!(command.action(), action);
            assert!(
                HotkeyCommand::from_parts(action, Some("left"), None, None, None, None).is_err(),
                "{name} rejects target fields"
            );
        }
        assert_eq!(
            KeyChord::parse("alt+=").unwrap(),
            KeyChord::parse("alt+equal").unwrap()
        );
        assert_eq!(
            KeyChord::parse("alt+-").unwrap(),
            KeyChord::parse("alt+minus").unwrap()
        );
    }

    #[test]
    fn every_action_round_trips() {
        for action in HotkeyAction::ALL {
            assert_eq!(HotkeyAction::parse(action.as_str()), Some(action));
        }
    }

    #[test]
    fn chain_edge_actions_parse_without_legacy_target_fields() {
        assert_eq!(
            HotkeyCommand::from_parts(
                HotkeyAction::parse("insertFirst").unwrap(),
                None,
                None,
                None,
                None,
                None,
            ),
            Ok(HotkeyCommand::InsertFirst)
        );
        assert_eq!(
            HotkeyCommand::from_parts(
                HotkeyAction::parse("insertLast").unwrap(),
                None,
                None,
                None,
                None,
                None,
            ),
            Ok(HotkeyCommand::InsertLast)
        );
        assert!(
            HotkeyCommand::from_parts(
                HotkeyAction::parse("insertFirst").unwrap(),
                Some("left"),
                None,
                None,
                None,
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn space_index_is_an_ordinal_and_stays_exclusive_with_the_other_targets() {
        assert_eq!(
            HotkeyCommand::from_parts(HotkeyAction::SwitchSpace, None, None, Some(2), None, None),
            Ok(HotkeyCommand::SwitchSpace(SpaceTarget::Index(2)))
        );
        assert_eq!(
            HotkeyCommand::from_parts(
                HotkeyAction::MoveContainerToSpace,
                None,
                None,
                Some(3),
                None,
                Some(true),
            ),
            Ok(HotkeyCommand::MoveContainerToSpace {
                target: SpaceTarget::Index(3),
                follow: true,
            })
        );
        assert_eq!(
            HotkeyCommand::SwitchSpace(SpaceTarget::Index(2)).summary(),
            "switchSpace index=2"
        );

        for (direction, space_id, index) in [
            (Some("next"), None, Some(2)),
            (None, Some("368"), Some(2)),
            (Some("next"), Some("368"), None),
            (None, None, Some(0)),
            (None, None, None),
        ] {
            assert!(
                HotkeyCommand::from_parts(
                    HotkeyAction::SwitchSpace,
                    direction,
                    space_id,
                    index,
                    None,
                    None
                )
                .is_err(),
                "accepted direction={direction:?} spaceId={space_id:?} index={index:?}"
            );
        }

        // `index` belongs to Space targets only.
        for (action, direction) in [
            (HotkeyAction::FocusLeft, None),
            (HotkeyAction::Swap, Some("left")),
            (HotkeyAction::FocusDisplay, Some("left")),
        ] {
            assert!(
                HotkeyCommand::from_parts(action, direction, None, Some(2), None, None).is_err(),
                "{} accepted index",
                action.as_str()
            );
        }
    }

    #[test]
    fn removed_tree_and_toggle_floating_actions_are_not_parseable() {
        for action in ["focusParent", "focusChild", "toggleFloating"] {
            assert_eq!(HotkeyAction::parse(action), None, "{action}");
        }
    }

    #[test]
    fn event_matching_requires_the_exact_modifiers_and_key_code() {
        let chord = KeyChord::parse("cmd+alt+h").unwrap();
        let table = KeyBindingTable::new([KeyBinding {
            chord,
            command: HotkeyCommand::Focus(FocusCommand::Left),
        }]);

        assert_eq!(
            table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
            Some(HotkeyAction::FocusLeft)
        );
        assert_eq!(
            table.action(
                KeyModifiers::COMMAND | KeyModifiers::OPTION | KeyModifiers::SHIFT,
                chord.key_code
            ),
            None
        );
        assert_eq!(table.action(KeyModifiers::COMMAND, chord.key_code), None);
        assert_eq!(
            table.action(
                KeyModifiers::COMMAND | KeyModifiers::OPTION,
                chord.key_code + 1
            ),
            None
        );
    }

    #[test]
    fn option_chords_match_symbol_keys_by_physical_key_code() {
        // On a US layout macOS rewrites the *characters* produced by Option+[
        // and Option+] to “ and ‘. Matching must use the physical key code, so
        // both symbol keys still resolve their bindings with Option held.
        let table = KeyBindingTable::new([
            KeyBinding {
                chord: KeyChord::parse("alt+[").unwrap(),
                command: HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Prev)),
            },
            KeyBinding {
                chord: KeyChord::parse("alt+]").unwrap(),
                command: HotkeyCommand::SwitchSpace(SpaceTarget::Step(SpaceStep::Next)),
            },
        ]);

        assert_eq!(
            table
                .command(KeyModifiers::OPTION, 33)
                .map(|binding| binding.command),
            Some(HotkeyCommand::SwitchSpace(SpaceTarget::Step(
                SpaceStep::Prev
            )))
        );
        assert_eq!(
            table
                .command(KeyModifiers::OPTION, 30)
                .map(|binding| binding.command),
            Some(HotkeyCommand::SwitchSpace(SpaceTarget::Step(
                SpaceStep::Next
            )))
        );
        // The symbol keys are Space switches only with Option held.
        assert_eq!(table.command(KeyModifiers::empty(), 33), None);
        assert_eq!(table.command(KeyModifiers::empty(), 30), None);
        // A neighbouring key code does not stand in for the bracket.
        assert_eq!(table.command(KeyModifiers::OPTION, 34), None);
    }

    #[test]
    fn programmatic_duplicate_chords_keep_the_first_binding() {
        let chord = KeyChord::parse("cmd+alt+h").unwrap();
        let table = KeyBindingTable::new([
            KeyBinding {
                chord,
                command: HotkeyCommand::Focus(FocusCommand::Left),
            },
            KeyBinding {
                chord,
                command: HotkeyCommand::Focus(FocusCommand::Right),
            },
        ]);

        assert_eq!(table.bindings().len(), 2);
        assert_eq!(table.distinct_chord_count(), 1);
        assert_eq!(
            table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
            Some(HotkeyAction::FocusLeft)
        );
    }

    #[test]
    fn empty_binding_tables_match_nothing_and_summarize_explicitly() {
        let table = KeyBindingTable::new([]);
        assert!(table.is_empty());
        assert_eq!(table.action(KeyModifiers::empty(), 0), None);
        assert_eq!(table.summary(), "(none)");
    }
}
