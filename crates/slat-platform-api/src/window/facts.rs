use slat_core::{ProcessId, Rect, WindowId, WindowLayer};

#[derive(Debug, Clone, PartialEq)]
pub struct WindowSnapshot {
    pub alpha: f64,
    pub sharing_state: i32,
    pub raw_layer: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub pid: ProcessId,
    pub app_name: Option<String>,
    pub layer: WindowLayer,
    pub is_on_screen: bool,
    pub snapshot: Option<WindowSnapshot>,
    pub cg_bounds: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindow {
    pub window: Window,
    pub frame: Option<Rect>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    /// Raw `AXIdentifier` when Accessibility exposes it. Auxiliary panels such
    /// as the system Open/Save panels keep a stable identifier even when their
    /// subrole varies across presentation modes.
    pub identifier: Option<String>,
    pub has_titlebar: bool,
    pub is_movable: bool,
    pub is_resizable: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
    pub is_hidden: bool,
    /// Transient token of this window's direct child `AXTabGroup`.
    ///
    /// `Some` only when Accessibility exposes exactly one direct `AXTabGroup`
    /// child at read time; native tab switches on the same app keep the same
    /// hash while the surface (`CGWindowID`) changes. `None` covers windows
    /// without tabs, a collapsed tab bar, and unreadable reads — it is never
    /// proof that no tabs exist.
    pub tab_group_hash: Option<u64>,
}

impl LiveWindow {
    pub fn id(&self) -> WindowId {
        self.window.id
    }

    pub fn app_name(&self) -> Option<&str> {
        self.window.app_name.as_deref()
    }

    pub fn layer(&self) -> WindowLayer {
        self.window.layer
    }

    pub fn is_on_screen(&self) -> bool {
        self.window.is_on_screen
    }

    /// A normal-layer window that is currently visible enough to receive a
    /// layout write. Tiling eligibility adds the standard-window shape checks.
    pub fn is_layout_writable(&self) -> bool {
        self.window.is_on_screen && self.is_layout_writable_ignoring_on_screen()
    }

    /// Whether the window remains open and eligible to stay in an inactive
    /// Known Space's roster. WindowServer clears `is_on_screen` for windows on
    /// non-visible Spaces, so off-Space retention must not treat `is_on_screen
    /// == false` as vanished or hidden.
    pub fn is_layout_writable_ignoring_on_screen(&self) -> bool {
        self.window.layer == WindowLayer::Normal
            && !self.is_minimized
            && !self.is_full_screen
            && !self.is_hidden
    }

    /// The Window Chain's entry whitelist. Dialog-like auxiliary windows are
    /// excluded by requiring the exact standard-window subrole.
    pub fn is_standard_window(&self) -> bool {
        self.subrole.as_deref() == Some(["AX", "StandardWindow"].concat().as_str())
    }

    pub fn is_tiling_eligible(&self) -> bool {
        self.is_layout_writable()
            && self.is_resizable
            && self.has_titlebar
            && self.is_standard_window()
    }

    /// Whether this read carried any Accessibility fact for the window.
    ///
    /// A read that could identify the CoreGraphics window but not its AX
    /// element (the adapter's `facts: None`) produces a window whose
    /// AX-derived fields all sit at their defaults: no title, no subrole, not
    /// resizable, no titlebar. That is a *missing* fact, not a window
    /// reporting itself as unidentified. Callers that would otherwise change
    /// retained state from these defaults must wait for a readable read
    /// (ADR-0032 constraint 3: a failed read is not "no change").
    ///
    /// `frame` is deliberately not consulted: it has a CoreGraphics source of
    /// its own (ADR-0032's CG-bounds-first rule), so a frame alone does not
    /// prove the AX element was read.
    pub fn has_accessibility_facts(&self) -> bool {
        self.title.is_some()
            || self.subrole.is_some()
            || self.identifier.is_some()
            || self.has_titlebar
            || self.is_movable
            || self.is_resizable
            || self.is_minimized
            || self.is_full_screen
    }
}
