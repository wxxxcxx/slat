use serde::{Deserialize, Serialize};

/// Read-only debug snapshot returned by the `dump` RPC.
///
/// The daemon builds this from facts it already owns; the CLI never reads AX
/// or triggers a reconcile to fill it in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpSnapshot {
    pub schema: String,
    /// `false` when the display inventory read failed. `displays` is then empty
    /// because the fact is unreadable, not because the machine has no display.
    #[serde(default = "default_true")]
    pub displays_readable: bool,
    pub displays: Vec<DumpDisplay>,
    /// Known Spaces no display lists. They are reported here with their
    /// windows instead of being attached to a guessed display.
    #[serde(default)]
    pub unowned_spaces: Vec<DumpSpace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpDisplay {
    pub display_id: String,
    pub name: String,
    pub frame: DumpRect,
    pub active: bool,
    pub main: bool,
    /// `false` when this display's Space inventory was unreadable, so an empty
    /// `spaces` list means "unknown", not "this display lists no Space".
    #[serde(default = "default_true")]
    pub spaces_readable: bool,
    pub spaces: Vec<DumpSpace>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpSpace {
    pub id: u64,
    /// Whether the display that owns this Space is currently showing it.
    pub current: bool,
    /// Whether the engine's own current Space is this one. Kept separate from
    /// `current` because the engine can lag the display's live answer.
    pub engine_current: bool,
    /// The owning display; `null` when no display lists the Space.
    pub display_id: Option<String>,
    /// The Space kind from the owning display's inventory; `null` when the
    /// inventory does not list the Space, so the kind is unknown.
    pub kind: Option<DumpSpaceKind>,
    /// Which tier of the ownership rule named the display.
    pub owner_rule: Option<DumpOwnerRule>,
    pub windows: Vec<DumpWindow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DumpSpaceKind {
    UserDesktop,
    FullscreenApp,
    Other,
}

/// The ownership-rule tier that named a Space's display (ADR-0035).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DumpOwnerRule {
    /// A display is showing the Space; no active-display tie-break was needed.
    Showing,
    /// Several displays are showing the Space; the active one owns it.
    ActiveShowing,
    /// No display is showing the Space; the first display listing it owns it.
    ListedOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DumpLayer {
    Tiling,
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DumpRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl DumpRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Which snapshot generation read a window's Accessibility facts.
///
/// `retained` means the newest generation did not enumerate the window, so the
/// title/frame/minimized values come from an older generation. Inventory facts
/// (`onscreen`, `pid`, `visible`) are always current.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpFactAge {
    pub generation: u64,
    pub retained: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpWindow {
    pub window_id: u32,
    /// The Known Space this window is managed under; always the Space whose
    /// `windows` list contains it.
    pub space_id: u64,
    /// The display that owns `space_id`; `null` when the Space has no owner.
    pub display_id: Option<String>,
    /// The ownership-rule tier that named `display_id`.
    pub owner_rule: Option<DumpOwnerRule>,
    /// The window's live Space attribution. `null` means the platform could not
    /// read it; an empty list is a readable "no Space claims it".
    pub live_spaces: Option<Vec<u64>>,
    pub standin_real_window_id: Option<u32>,
    pub slot: Option<usize>,
    pub layer: DumpLayer,
    pub app_name: Option<String>,
    pub pid: Option<i32>,
    pub title: Option<String>,
    pub layout: Option<DumpRect>,
    pub real: Option<DumpRect>,
    pub parked_frame: Option<DumpRect>,
    pub parked: bool,
    pub standin: bool,
    /// WindowServer's on-screen fact (plus AX minimized/hidden and Spool's own
    /// park state). For a snapshot proxy (`standin = true`) this reports whether
    /// Spool's resident stand-in cover is currently presented, so a proxy that
    /// exists only in Layout Memory is not reported as on screen. Read from the
    /// newest snapshot generation every time, so a window that moved to another
    /// Space reports `onscreen = false` on the next generation instead of
    /// repeating the value from when its facts were read.
    pub onscreen: bool,
    /// Which generation read this window's AX facts; `None` when there are no
    /// AX facts to show. `retained` marks a title/frame that the newest
    /// generation did not re-read.
    pub facts_age: Option<DumpFactAge>,
    /// Whether the window belongs to a Visible Space (see `onscreen` for the
    /// Space-independent fact). `true` requires both a Visible Space membership
    /// and an on-screen window; `null` means the Space membership or the
    /// visible-Space inventory could not be read, so visibility is unknown.
    pub visible: Option<bool>,
    pub focused: bool,
    pub slot_ratios: Vec<f64>,
    pub ignore_reason: Option<String>,
    /// The window rule that matched this window, if any. `index` is the
    /// 1-based position `spool rules list` prints.
    pub rule: Option<DumpRule>,
    /// How far the matched rule's action has progressed: `applied`,
    /// `deferred`, `failed`, `pending` or `overridden`. `noMatch` means the
    /// rules were evaluated and none matched; `None` means no decision yet.
    pub rule_application: Option<String>,
    /// The readable reason a rule action is deferred or failed. `None` when
    /// the action has no detail to report.
    pub rule_detail: Option<String>,
    /// Where the rule verdict came from: `startup` for a window adopted when
    /// the daemon started (`windowRules.adoptExisting`), `new` for a window
    /// that appeared afterwards. `None` when window rules are off, so no
    /// verdict has an origin to label.
    pub rule_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpRule {
    pub index: usize,
    pub name: Option<String>,
    pub action: String,
}

impl DumpSpace {
    /// Tiling rows follow Window Chain slot order; floating rows follow the
    /// flat layer in stable WindowID order.
    pub fn sort_windows(&mut self) {
        self.windows.sort_by(|left, right| {
            let layer = layer_rank(left.layer).cmp(&layer_rank(right.layer));
            layer
                .then_with(|| {
                    left.slot
                        .unwrap_or(usize::MAX)
                        .cmp(&right.slot.unwrap_or(usize::MAX))
                })
                .then_with(|| left.window_id.cmp(&right.window_id))
        });
    }
}

fn layer_rank(layer: DumpLayer) -> u8 {
    match layer {
        DumpLayer::Tiling => 0,
        DumpLayer::Floating => 1,
    }
}
