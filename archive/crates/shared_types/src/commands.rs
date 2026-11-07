//! The Spool action vocabulary.
//!
//! Every way of telling the window manager to do something funnels through
//! [`Action`]: the built-in Bar, the resource command interface, an
//! embedded Lua `init.lua`, and the loadable Lua client module. This crate owns
//! the types and their argv encoding ([`parse_action`] / [`Action::to_argv`]).

use serde::{Deserialize, Serialize};

pub use crate::argv::{ParseError, parse_action};

/// Represents a cardinal or directional choice for window manipulation.
///
/// Speaks two spellings, chosen by format. A human-readable one (JSON, the Lua
/// table API) accepts either a direction name (`"east"`) or a 1-based position
/// (`3`, meaning the third column). The binary wire — postcard — reads and
/// writes the derived [`DirectionRepr`] spelling, because `untagged` needs the
/// format to say what the next value *is* and postcard cannot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Direction {
    North,
    South,
    West,
    East,
    First,
    Last,
    Nth(usize),
}

impl Direction {
    #[must_use]
    pub fn reverse(&self) -> Self {
        match self {
            Direction::North => Direction::South,
            Direction::South => Direction::North,
            Direction::West => Direction::East,
            Direction::East => Direction::West,
            Direction::First => Direction::Last,
            Direction::Last => Direction::First,
            Direction::Nth(index) => Direction::Nth(*index),
        }
    }

    /// Parses a direction name. Positions are not accepted; see
    /// [`Direction::parse_positional`].
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `name` is not a recognized direction name.
    pub fn parse(name: &str) -> Result<Self, ParseError> {
        Ok(match name {
            "north" => Direction::North,
            "south" => Direction::South,
            "west" => Direction::West,
            "east" => Direction::East,
            "first" => Direction::First,
            "last" => Direction::Last,
            other => return Err(ParseError::new(format!("unhandled direction '{other}'"))),
        })
    }

    /// Parses a direction name or a 1-based position (`"3"` → `Nth(2)`).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `input` is neither a recognized direction name
    /// nor a positive integer.
    pub fn parse_positional(input: &str) -> Result<Self, ParseError> {
        match input.parse::<usize>() {
            Ok(0) => Err(ParseError::new("window numbers start at 1")),
            Ok(number) => Ok(Direction::Nth(number - 1)),
            Err(_) => Direction::parse(input),
        }
    }

    /// The argv token this direction encodes to.
    #[must_use]
    pub fn token(&self) -> String {
        match self {
            Direction::North => "north".into(),
            Direction::South => "south".into(),
            Direction::West => "west".into(),
            Direction::East => "east".into(),
            Direction::First => "first".into(),
            Direction::Last => "last".into(),
            Direction::Nth(index) => (index + 1).to_string(),
        }
    }
}

/// The plain, externally tagged spelling of [`Direction`], used on the wire.
///
/// A binary format cannot decode the flexible `"east"`-or-`3` form below —
/// `untagged` works by asking the format what the next value *is*, which only a
/// self-describing one can answer. This mirror carries the same variants with a
/// derived impl, so the wire gets a discriminant and a payload.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum DirectionRepr {
    North,
    South,
    West,
    East,
    First,
    Last,
    Nth(usize),
}

impl From<DirectionRepr> for Direction {
    fn from(repr: DirectionRepr) -> Self {
        match repr {
            DirectionRepr::North => Self::North,
            DirectionRepr::South => Self::South,
            DirectionRepr::West => Self::West,
            DirectionRepr::East => Self::East,
            DirectionRepr::First => Self::First,
            DirectionRepr::Last => Self::Last,
            DirectionRepr::Nth(index) => Self::Nth(index),
        }
    }
}

impl From<&Direction> for DirectionRepr {
    fn from(direction: &Direction) -> Self {
        match direction {
            Direction::North => Self::North,
            Direction::South => Self::South,
            Direction::West => Self::West,
            Direction::East => Self::East,
            Direction::First => Self::First,
            Direction::Last => Self::Last,
            Direction::Nth(index) => Self::Nth(*index),
        }
    }
}

impl Serialize for Direction {
    /// The exact inverse of the [`Deserialize`] impl below, and it has to be:
    /// `Action` travels as a JSON string inside the binary wire (see
    /// `wire::named_action`), so a `Direction` the daemon receives was written
    /// by this impl. Emitting `{"nth":3}` here while the reader accepts only
    /// `"east"` or `3` made every numbered selection — `window focus --nth` —
    /// undecodable at the daemon and reported to the caller as
    /// `acceptance_unknown`.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !serializer.is_human_readable() {
            return DirectionRepr::from(self).serialize(serializer);
        }
        match self {
            Direction::Nth(index) => {
                // The reader takes the position as `i64`; refusing rather than
                // emitting a number it would reject keeps the pair invertible
                // for every input instead of almost every input.
                let position = index
                    .checked_add(1)
                    .and_then(|position| i64::try_from(position).ok())
                    .ok_or_else(|| serde::ser::Error::custom("window number is out of range"))?;
                serializer.serialize_i64(position)
            }
            named => serializer.serialize_str(&named.token()),
        }
    }
}

impl<'de> Deserialize<'de> for Direction {
    /// From a human-readable format, accepts `"east"` or `3`, so a Lua caller
    /// can write either `{ direction = "east" }` or `{ number = 3 }` and get the
    /// same enum. From a binary one — the wire — reads the derived spelling,
    /// because the flexible form is undecodable there and unnecessary: nothing
    /// hand-writes a request.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The two spellings a human-readable format accepts.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Name(String),
            Position(i64),
        }

        if !deserializer.is_human_readable() {
            return DirectionRepr::deserialize(deserializer).map(Direction::from);
        }

        match Repr::deserialize(deserializer)? {
            Repr::Name(name) => Direction::parse(&name).map_err(serde::de::Error::custom),
            Repr::Position(number) => usize::try_from(number)
                .ok()
                .filter(|number| *number > 0)
                .map(|number| Direction::Nth(number - 1))
                .ok_or_else(|| serde::de::Error::custom("window numbers start at 1")),
        }
    }
}

/// Axis affected by a window resize action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeAxis {
    Width,
    Height,
}

impl ResizeAxis {
    /// # Errors
    ///
    /// Returns [`ParseError`] if `input` is not a recognized resize axis.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        Ok(match input {
            "width" => Self::Width,
            "height" => Self::Height,
            other => return Err(ParseError::new(format!("unhandled resize axis '{other}'"))),
        })
    }

    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Width => "width",
            Self::Height => "height",
        }
    }
}

/// Direction used when growing or shrinking a window dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeDirection {
    Grow,
    Shrink,
}

/// Direction used when focusing the next window in a stable tier order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusStep {
    Next,
    Previous,
}

impl FocusStep {
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Previous => "previous",
        }
    }
}

impl ResizeDirection {
    /// # Errors
    ///
    /// Returns [`ParseError`] if `input` is not a recognized resize direction.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        Ok(match input {
            "grow" => ResizeDirection::Grow,
            "shrink" => ResizeDirection::Shrink,
            other => {
                return Err(ParseError::new(format!(
                    "unhandled resize direction '{other}'"
                )));
            }
        })
    }

    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            ResizeDirection::Grow => "grow",
            ResizeDirection::Shrink => "shrink",
        }
    }
}

/// Controls whether focus follows the window after a move operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveFocus {
    Follow,
    Stay,
}

/// Which side of an existing layout column receives a dragged column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Before,
    After,
}

impl MoveFocus {
    /// `follow = true` is the default everywhere a caller can choose.
    #[must_use]
    pub fn follows(follow: bool) -> Self {
        if follow { Self::Follow } else { Self::Stay }
    }
}

/// Where the focused window sits on its display; also the range the strip may
/// scroll within. Replaces the `auto_center` boolean.
///
/// It lives with the action vocabulary because [`Action`] carries it — a
/// reveal's mode is a command argument — while the daemon's `position` module
/// owns the strip-offset arithmetic built on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionMode {
    /// The focused window is centered on the display.
    Center,
    /// The focused window is pinned to the display's left edge.
    Left,
    /// The focused window is pinned to the display's right edge.
    Right,
    /// The focused window only has to be fully visible; whitespace is tolerated.
    #[default]
    Visible,
    /// The focused window is fully visible, wasting as little display as it can.
    Packed,
}

impl PositionMode {
    /// Parses the argv spelling of a mode. The one-base-10 numeric spellings a
    /// direction accepts do not apply here; only the names do.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `input` is not a recognized position mode.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        Ok(match input {
            "center" => Self::Center,
            "left" => Self::Left,
            "right" => Self::Right,
            "visible" => Self::Visible,
            "packed" => Self::Packed,
            other => {
                return Err(ParseError::new(format!(
                    "unhandled position mode '{other}'"
                )));
            }
        })
    }

    /// The argv token a mode encodes to, the inverse of [`Self::parse`].
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Center => "center",
            Self::Left => "left",
            Self::Right => "right",
            Self::Visible => "visible",
            Self::Packed => "packed",
        }
    }
}

/// Defines the various operations that can be performed on windows.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Focuses on a window in the specified `Direction`.
    Focus(Direction),
    /// Moves the current window in the specified `Direction`. Tiled windows
    /// are reordered in the layout; floating windows move geometrically.
    Move(Direction),
    /// Centers the currently focused window on the display.
    Center,
    /// Grows or shrinks one dimension of the focused window.
    Resize {
        axis: ResizeAxis,
        direction: ResizeDirection,
    },
    /// Resizes the focused window to an exact display-width ratio.
    SetWidth(f64),
    /// Maximizes the focused window, or restores its previous size.
    Maximize,
    /// Moves the focused window to the next available display.
    ToNextDisplay(MoveFocus),
    /// Distributes heights equally among windows in the focused stack.
    Equalize,
    /// Makes all columns in the active strip the same width as the focused window.
    Balance,
    /// Toggles the focused window between tiled and floating layout modes.
    ToggleFloating,
    /// Toggles the focused tiled item between an independent column and a
    /// stack on its left.
    ToggleStack,
    /// Resizes and repositions the focused window to fit within the visible viewport
    /// (including edge padding).
    Snap,
    /// Focuses the Space's last-focused floating window.
    FocusFloating,
    /// Focuses the Space's last-focused tiled window.
    FocusTiled,
    /// Focuses the other tiled/floating tier, raising it as part of focus.
    FocusOtherLayer,
    /// Focuses the next or previous window in the current tiled/floating tier.
    /// Append new operations below this variant to preserve postcard discriminants.
    FocusStep(FocusStep),
    /// Parks/restores the current Space's tiled windows at the screen edge.
    ToggleTiledVisibility,
    /// Scrolls the focused window into view under `mode`, or the configured
    /// position mode when omitted.
    ///
    /// The way back after a manual scroll parks the focused window out of view:
    /// exactly one scroll-into-view, through the same clamped writer a focus
    /// change uses. A floating focused window belongs to no strip, so there is
    /// nothing to scroll and the command does nothing.
    Reveal { mode: Option<PositionMode> },
    /// Advances the focused window to the next configured width preset, wrapping
    /// at the end. Both tiled columns and floating windows interpret presets
    /// against the usable viewport; side chrome never changes the basis.
    ///
    /// Appended last to preserve every earlier postcard discriminant.
    CycleWidth,
}

/// Which Tabs column a discrete previous/next command targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabsCommandTarget {
    /// The column containing the confirmed focused window.
    Focused,
    /// The Tabs column under the pointer on the active display.
    Pointer,
}

impl TabsCommandTarget {
    /// Parses the argv spelling of a target.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] if `input` is not `focused` or `pointer`.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        Ok(match input {
            "focused" => Self::Focused,
            "pointer" => Self::Pointer,
            other => return Err(ParseError::new(format!("unhandled tabs target '{other}'"))),
        })
    }

    /// The argv token this target encodes to.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Focused => "focused",
            Self::Pointer => "pointer",
        }
    }
}

/// Defines operations that can be performed on the mouse.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseMove {
    /// Moves the mouse pointer to the next available display.
    ToNextDisplay,
}

/// A serializable request for the window manager to perform a state transition
/// or runtime effect. Dispatching an action may legitimately be a no-op when
/// its preconditions are not met.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// An action targeting a window with a specific `Operation`.
    Window(Operation),
    /// An action targeting the mouse with a specific `MouseMove`.
    Mouse(MouseMove),
    /// Focuses the exact Spool-known window. If it belongs to a parked virtual
    /// workspace, that row is selected first.
    FocusWindow {
        window_id: i32,
    },
    /// Requests that macOS focus an existing native Space.
    FocusSpace {
        space_id: u64,
    },
    /// Requests that macOS move a window to an existing native Space.
    MoveWindowToSpace {
        window_id: i32,
        space_id: u64,
        move_focus: MoveFocus,
    },
    /// Requests creation of a native Space on a display.
    CreateSpace {
        display_id: u32,
    },
    /// Requests deletion of an existing native Space.
    DeleteSpace {
        space_id: u64,
    },
    /// Collapses or expands the Bar on the active display.
    ///
    /// Runtime-only presentation state: it is never persisted and every Bar
    /// starts expanded.
    ToggleBarCollapse,
    /// Quits the window manager application.
    Quit,
    /// Restarts the window manager service.
    Restart,
    PrintState,
    /// Reconciles Spool's tracked windows with the current macOS inventory.
    ReconcileWindows,
    /// Invokes a Lua keybind handler by its registry id (see the daemon's
    /// `crate::lua`). Never produced by parsing; the runtime issues it directly.
    Lua(u32),
    /// A snapshot-bound plan a Lua handler produced by transforming a `WindowSet`.
    /// Window-addressed, unlike every other action here, and applied
    /// best-effort: see `ecs::layout_ops`. Never produced by parsing.
    Layout(crate::windowset::LayoutPlan),
    /// Reorders the complete tiled column containing `window_id` relative to
    /// the complete tiled column containing `anchor_window_id`.
    ReorderColumn {
        window_id: i32,
        anchor_window_id: i32,
        placement: Placement,
    },
    /// Moves the complete tiled column containing `window_id` to another
    /// native Space while preserving stack/tab structure and member order.
    MoveColumnToSpace {
        window_id: i32,
        space_id: u64,
        move_focus: MoveFocus,
    },
    // IPC encodes actions and their nested operations by serde name.
    // Renaming a variant or field changes that wire contract.
    /// Requests the system Mission Control overview.
    MissionControl,
    /// Requests the system Show Desktop overview.
    ShowDesktop,
    /// Focuses the exact window, switching to `space_id` first when that is not
    /// the Space macOS is showing, and focusing it once it has arrived.
    ///
    /// The two halves cannot be split across a plain `FocusWindow` and a
    /// `FocusSpace`: `FocusWindow` refuses a window it cannot confirm on the
    /// visible Space, because focusing a window in a Space that is not up yet is
    /// unreliable, and a switch alone loses which window was meant.
    FocusWindowInSpace {
        window_id: i32,
        space_id: u64,
    },
    /// Operates directly on an explicitly selected window, without focusing it.
    TargetedWindow {
        window_id: i32,
        operation: Operation,
    },
    /// Resolves the focused window at execution time for a native transfer.
    MoveFocusedWindowToSpace {
        space_id: u64,
        move_focus: MoveFocus,
    },
    /// Selects retained layout state by its owning Space and column ordinal.
    SpaceLayout {
        space_id: Option<u64>,
        operation: SpaceLayoutOperation,
    },
    /// Selects one item of a Column Tabs column outright, by identity.
    ///
    /// This is the click path: the bar names the Space, the column, and the stack
    /// item it drew, never a screen coordinate, so admission resolves the target
    /// from current state instead of guessing which window lies under a point.
    /// `generation` is the strip structure revision the bar was built from; a
    /// click whose generation no longer matches is a no-op.
    ///
    /// Unlike [`Self::TabsStep`] this is an explicit user selection: it updates
    /// the remembered selection and then focuses and raises the item's
    /// representative window.
    TabsSelect {
        space_id: u64,
        column_id: u64,
        item_id: u64,
        generation: u64,
    },
    /// Moves the active visible Tabs column's local remembered selection.
    ///
    /// This is presentation-only: it never focuses, raises, or writes a window.
    /// Also accepts the deprecated wire spelling `DeckStep`.
    #[serde(alias = "DeckStep")]
    TabsStep {
        direction: FocusStep,
        target: TabsCommandTarget,
    },
    /// Feeds one raw vertical scroll delta into the target Tabs column.
    ///
    /// Deltas are accumulated per column. The explicit threshold overrides the
    /// configured global default, and at most one item step is emitted per
    /// command. Also accepts the deprecated wire spelling `DeckScroll`.
    #[serde(alias = "DeckScroll")]
    TabsScroll {
        delta: f64,
        target: TabsCommandTarget,
        threshold: Option<f64>,
    },
}

/// Original column slot width, independent of observed window geometry.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnWidth {
    Inherit,
    Points(f64),
    Ratio(f64),
}

/// One `space layout column-mode` spelling.
///
/// The command names no column: it acts on the focused column of the active
/// Space. `Clear` returns that column to the configured default, and `Cycle`
/// pins the opposite of the mode the column presents in right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnModeCommand {
    Stack,
    Tabs,
    Clear,
    Cycle,
}

impl ColumnModeCommand {
    /// The argv spelling, shared by the CLI and Lua's `spool.run`.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::Stack => "stack",
            Self::Tabs => "tabs",
            Self::Clear => "clear",
            Self::Cycle => "cycle",
        }
    }

    /// Parses one argv spelling.
    #[must_use]
    pub fn from_spelling(value: &str) -> Option<Self> {
        match value {
            "stack" => Some(Self::Stack),
            "tabs" => Some(Self::Tabs),
            "clear" => Some(Self::Clear),
            "cycle" => Some(Self::Cycle),
            _ => None,
        }
    }
}

/// Space-owned arrangement; column numbers are one-based retained ordinals.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceLayoutOperation {
    SetWidth {
        column: usize,
        width: ColumnWidth,
    },
    Equalize {
        column: Option<usize>,
    },
    Balance {
        reference_column: Option<usize>,
    },
    ToggleTiledVisibility,
    /// Pins, clears, or cycles the focused column's Stack/Tabs mode.
    ///
    /// This addresses the focused column, not an ordinal, so it carries no
    /// column number.
    ColumnMode {
        command: ColumnModeCommand,
    },
}

/// One membership candidate and the live window and Space it belongs to.
///
/// The declared Space comes from the candidate; the live window id and Space id
/// are the caller's claims, accepted only when the candidate's cached identity
/// agrees with a tracked window and the Space exists as a user Space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreMembershipBinding {
    /// Index into the candidate document's membership entries.
    pub candidate_membership: usize,
    /// The live native window id.
    pub target_window_id: i32,
    /// The live native Space id.
    pub target_space: u64,
}

#[cfg(test)]
mod tests {
    use super::Direction;

    fn render(direction: &Direction) -> String {
        serde_json::to_string(direction).expect("directions render as JSON")
    }

    #[test]
    fn every_direction_survives_the_json_spelling() {
        for direction in [
            Direction::North,
            Direction::South,
            Direction::West,
            Direction::East,
            Direction::First,
            Direction::Last,
            Direction::Nth(0),
            Direction::Nth(2),
        ] {
            let text = render(&direction);
            let decoded: Direction = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{direction:?} rendered as {text}: {error}"));
            assert_eq!(decoded, direction, "{direction:?} rendered as {text}");
        }
    }

    /// The numbered form moves between the two spellings by design: a position
    /// on the wire, `Nth` in memory. `Action` reaches the daemon as JSON, so a
    /// renderer that disagrees with the reader settles nothing about ordering.
    #[test]
    fn a_numbered_direction_renders_as_the_one_based_position() {
        assert_eq!(render(&Direction::Nth(2)), "3");
        assert_eq!(render(&Direction::East), "\"east\"");
    }
}
