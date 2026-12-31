//! The hybrid-window facts one Toast window reports.
//!
//! These are read straight off the AppKit window (the four collection bits,
//! the level and the click-through flag), never re-derived from the domain
//! spec: a spec that says "all Spaces" and a window that joined only the
//! current Space must be distinguishable from the outside. The March 2026
//! incident that sent Toast windows into Mission Control came from a missing
//! `NSWindowCollectionBehavior` bit, so `transient`, `ignores_cycle`,
//! `can_join_all_spaces` and `full_screen_auxiliary` are explicit facts
//! (`.scratch/toast-window/spec.md`).

use objc2_app_kit::NSWindowCollectionBehavior;
use slat_platform_api::legacy::{DisplayId, Rect};

/// What one resident Toast window currently is and holds.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastWindowFacts {
    /// The display whose Toast window this is.
    pub display_id: DisplayId,
    /// `NSWindow.windowNumber`; zero for a window that never materialised.
    pub window_number: isize,
    /// `NSWindow.level` as AppKit reports it.
    pub window_level: isize,
    /// `NSWindowCollectionBehaviorTransient`.
    pub transient: bool,
    /// `NSWindowCollectionBehaviorIgnoresCycle`.
    pub ignores_cycle: bool,
    /// `NSWindowCollectionBehaviorCanJoinAllSpaces`.
    pub can_join_all_spaces: bool,
    /// `NSWindowCollectionBehaviorFullScreenAuxiliary`.
    pub full_screen_auxiliary: bool,
    /// `NSWindow.ignoresMouseEvents`: unconditionally true for a Toast.
    pub ignores_mouse_events: bool,
    /// In-flight Toasts on this window: zero or one (global latest-wins).
    pub active_toast_count: usize,
    /// The display's full frame, in engine coordinates.
    pub frame: Rect,
}

impl ToastWindowFacts {
    /// Assemble the facts from raw AppKit read-backs. The window's own
    /// `facts()` is the only production caller; splitting the mapping out lets
    /// a deterministic test prove that every collection bit reaches the facts
    /// (a dropped bit is invisible on screen until Mission Control shows the
    /// hint as an ordinary window).
    pub(crate) fn from_readback(
        display_id: DisplayId,
        window_number: isize,
        window_level: isize,
        behavior: NSWindowCollectionBehavior,
        ignores_mouse_events: bool,
        active_toast_count: usize,
        frame: Rect,
    ) -> Self {
        Self {
            display_id,
            window_number,
            window_level,
            transient: behavior.contains(NSWindowCollectionBehavior::Transient),
            ignores_cycle: behavior.contains(NSWindowCollectionBehavior::IgnoresCycle),
            can_join_all_spaces: behavior.contains(NSWindowCollectionBehavior::CanJoinAllSpaces),
            full_screen_auxiliary: behavior
                .contains(NSWindowCollectionBehavior::FullScreenAuxiliary),
            ignores_mouse_events,
            active_toast_count,
            frame,
        }
    }
}
