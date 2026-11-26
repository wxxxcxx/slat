//! JSON-RPC-shaped DTOs shared by the Rust daemon and generated Swift client.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use typeshare::typeshare;

/// Stable wire schema exposed by `status` and shared contract tests.
pub const RPC_SCHEMA: &str = "spool-rpc-v1";

/// In-memory daemon scheduling metrics exposed by `status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineLoopStatus {
    pub target_hz: u32,
    pub actual_hz: f64,
    pub completed_loops: u64,
    pub overrun_loops: u64,
    pub last_frame_milliseconds: f64,
    pub max_frame_milliseconds: f64,
    #[serde(default = "daemon_lifetime_scope")]
    pub max_frame_milliseconds_scope: String,
    #[serde(default)]
    pub dirty_reason_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub completed_reconciles: u64,
}

fn daemon_lifetime_scope() -> String {
    "daemonLifetime".into()
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RPCRequest {
    pub id: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<HashMap<String, String>>,
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RPCResponse {
    pub id: String,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RPCResponse {
    pub fn success(id: impl Into<String>, data: Value) -> Self {
        Self {
            id: id.into(),
            success: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn failure(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            success: false,
            data: None,
            error: Some(message.into()),
        }
    }
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingMove {
    pub dx: f64,
    pub dy: f64,
}

impl FloatingMove {
    pub fn new(dx: f64, dy: f64) -> Option<Self> {
        (dx.is_finite() && dy.is_finite()).then_some(Self { dx, dy })
    }
}

#[typeshare(swift = "CaseIterable")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RPCMethod {
    Status,
    Reconcile,
    Focus,
    Toggle,
    Rescue,
    Swap,
    Layout,
    Quit,
    MoveWindow,
    FloatingMove,
    ResizeWindow,
    ToggleFloating,
    Tree,
    SwitchSpace,
    MoveContainerToSpace,
    FocusDisplay,
    MoveContainerToDisplay,
    Maximize,
    Dump,
}

impl RPCMethod {
    pub const ALL: [Self; 19] = [
        Self::Status,
        Self::Reconcile,
        Self::Focus,
        Self::Toggle,
        Self::Rescue,
        Self::Swap,
        Self::Layout,
        Self::Quit,
        Self::MoveWindow,
        Self::FloatingMove,
        Self::ResizeWindow,
        Self::ToggleFloating,
        Self::Tree,
        Self::SwitchSpace,
        Self::MoveContainerToSpace,
        Self::FocusDisplay,
        Self::MoveContainerToDisplay,
        Self::Maximize,
        Self::Dump,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Reconcile => "reconcile",
            Self::Focus => "focus",
            Self::Toggle => "toggle",
            Self::Rescue => "rescue",
            Self::Swap => "swap",
            Self::Layout => "layout",
            Self::Quit => "quit",
            Self::MoveWindow => "moveWindow",
            Self::FloatingMove => "floatingMove",
            Self::ResizeWindow => "resizeWindow",
            Self::ToggleFloating => "toggleFloating",
            Self::Tree => "tree",
            Self::SwitchSpace => "switchSpace",
            Self::MoveContainerToSpace => "moveContainerToSpace",
            Self::FocusDisplay => "focusDisplay",
            Self::MoveContainerToDisplay => "moveContainerToDisplay",
            Self::Maximize => "maximize",
            Self::Dump => "dump",
        }
    }

    pub fn parse(method: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == method)
    }
}

impl RPCRequest {
    pub fn with_method(id: impl Into<String>, method: RPCMethod) -> Self {
        Self {
            id: id.into(),
            method: method.as_str().into(),
            params: None,
        }
    }

    pub fn typed_method(&self) -> Option<RPCMethod> {
        RPCMethod::parse(&self.method)
    }
}

impl std::fmt::Display for RPCMethod {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{FloatingMove, RPCMethod, RPCRequest};

    #[test]
    fn typed_methods_are_the_single_wire_vocabulary() {
        for method in RPCMethod::ALL {
            assert_eq!(RPCMethod::parse(method.as_str()), Some(method));
            assert_eq!(
                RPCRequest::with_method("id", method).typed_method(),
                Some(method)
            );
        }
        assert_eq!(RPCMethod::parse("custom"), None);
    }

    #[test]
    fn floating_move_is_a_finite_pixel_command_with_the_stable_wire_name() {
        assert_eq!(
            RPCMethod::parse("floatingMove"),
            Some(RPCMethod::FloatingMove)
        );
        assert_eq!(
            FloatingMove::new(1.5, -24.0),
            Some(FloatingMove { dx: 1.5, dy: -24.0 })
        );
        assert_eq!(
            FloatingMove::new(0.0, 0.0),
            Some(FloatingMove { dx: 0.0, dy: 0.0 })
        );
        assert_eq!(FloatingMove::new(f64::NAN, 0.0), None);
        assert_eq!(FloatingMove::new(0.0, f64::INFINITY), None);
    }
}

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
    /// park state). Read from the newest snapshot generation every time, so a
    /// window that moved to another Space reports `onscreen = false` on the
    /// next generation instead of repeating the value from when its facts were
    /// read.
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

#[cfg(test)]
mod dump_tests {
    use super::{DumpDisplay, DumpLayer, DumpRect, DumpSnapshot, DumpSpace, DumpWindow};

    fn window(window_id: u32, layer: DumpLayer, slot: Option<usize>) -> DumpWindow {
        DumpWindow {
            window_id,
            space_id: 1,
            display_id: Some("main".into()),
            owner_rule: Some(super::DumpOwnerRule::Showing),
            live_spaces: Some(vec![1]),
            standin_real_window_id: None,
            slot,
            layer,
            app_name: None,
            pid: None,
            title: None,
            layout: None,
            real: None,
            parked_frame: None,
            parked: false,
            standin: false,
            onscreen: true,
            facts_age: None,
            visible: Some(true),
            focused: false,
            slot_ratios: Vec::new(),
            ignore_reason: None,
            rule: None,
            rule_application: None,
            rule_detail: None,
        }
    }

    #[test]
    fn dump_json_is_snake_case_and_missing_fields_are_null() {
        let snapshot = DumpSnapshot {
            schema: "spool-rpc-v1".into(),
            displays_readable: true,
            displays: vec![DumpDisplay {
                display_id: "main".into(),
                name: "Main".into(),
                frame: DumpRect::new(0.0, 0.0, 1920.0, 1080.0),
                active: true,
                main: true,
                spaces_readable: true,
                spaces: vec![DumpSpace {
                    id: 1,
                    current: true,
                    engine_current: true,
                    display_id: Some("main".into()),
                    kind: Some(super::DumpSpaceKind::UserDesktop),
                    owner_rule: Some(super::DumpOwnerRule::Showing),
                    windows: vec![window(3, DumpLayer::Tiling, Some(0))],
                }],
            }],
            unowned_spaces: Vec::new(),
        };
        let value = serde_json::to_value(&snapshot).unwrap();
        assert!(value.get("display_id").is_none());
        let display = &value["displays"][0];
        assert_eq!(display["display_id"], "main");
        let space = &display["spaces"][0];
        assert_eq!(space["display_id"], "main");
        assert_eq!(space["engine_current"], true);
        assert_eq!(space["kind"], "user_desktop");
        assert_eq!(space["owner_rule"], "showing");
        let window = &space["windows"][0];
        assert_eq!(window["window_id"], 3);
        assert_eq!(window["space_id"], 1);
        assert_eq!(window["display_id"], "main");
        assert_eq!(window["owner_rule"], "showing");
        assert_eq!(window["live_spaces"], serde_json::json!([1]));
        assert!(window["app_name"].is_null());
        assert!(window["title"].is_null());
        assert!(window["layout"].is_null());
        assert!(window["standin_real_window_id"].is_null());
        assert!(window["parked_frame"].is_null());
        assert!(window["ignore_reason"].is_null());
        assert_eq!(window["onscreen"], true);
        assert_eq!(window["visible"], true);
    }

    #[test]
    fn dump_space_windows_sort_tiling_by_slot_then_floating_by_window_id() {
        let mut space = DumpSpace {
            id: 1,
            current: true,
            engine_current: true,
            display_id: Some("main".into()),
            kind: Some(super::DumpSpaceKind::UserDesktop),
            owner_rule: Some(super::DumpOwnerRule::Showing),
            windows: vec![
                window(9, DumpLayer::Floating, None),
                window(2, DumpLayer::Tiling, Some(1)),
                window(5, DumpLayer::Floating, None),
                window(8, DumpLayer::Tiling, Some(0)),
            ],
        };
        space.sort_windows();
        let ids: Vec<u32> = space
            .windows
            .iter()
            .map(|window| window.window_id)
            .collect();
        assert_eq!(ids, vec![8, 2, 5, 9]);
    }
}
