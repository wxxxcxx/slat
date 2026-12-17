//! Which tiled Slot the pointer hovers right now (ADR-0043 §2/§5, ticket 142).
//!
//! The Slot Drag Handle belongs to the window under the pointer, not to the
//! focused window: pointing at a tiled window shows that window's bar without
//! moving focus first. This module resolves the pointer to one tiled Slot from
//! the WindowServer hit-test order; the placement, the reveal machine and the
//! gesture all read the result.
//!
//! A target survives a pointer that hovers nothing: the exit debounce must run
//! on the bar the pointer just left (ADR-0043 §5). It does NOT survive the
//! pointer resting on a window that is not a tiled leaf — a floating window,
//! a foreign window, a stand-in. There the bar retracts on the spot, because
//! the window under the pointer is what the user is pointing at, and ADR-0043
//! §2 says no Slot Drag Handle appears for it. Without this the previous
//! Slot's bar would keep hanging over the floating window until the exit
//! delay expired, and could still be pressed.

use crate::engine_host::EngineHost;
use crate::identity_bridge::legacy_logical_to_surface;
use spool_domain::{
    DiagnosticsReporting, InteractionPresentationSpec, Point, ProcessId, WindowId, WindowWriting,
};

/// What the pointer resolved to on this event.
enum HoverTarget {
    /// The window stack could not be read. A transient read failure is not
    /// evidence that the pointer left, so the previous target survives.
    Unreadable,
    /// The pointer is over no tiled Slot: empty desktop, or this Space's own
    /// window set does not cover the point. The previous target survives so
    /// the exit debounce runs on the handle the pointer just left.
    EmptyDesktop,
    /// The pointer is over a window that is not a tiled leaf — a floating
    /// window, a foreign window, a stand-in. Nothing may hang over it, so the
    /// previous target is dropped at once.
    ForeignWindow,
    Hovered(WindowId),
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: crate::engine_host::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Resolve the tiled Slot under the pointer and adopt it as the handle's
    /// source. Returns whether the presented bar must be re-delivered.
    pub(in crate::engine_host) fn refresh_slot_handle_hovered(&mut self, point: Point) -> bool {
        let target = self.slot_handle_hover_target(point);
        // The reveal region must stop counting while a window that must never
        // carry a bar holds the pointer; a read failure says nothing about the
        // pointer, so the previous verdict stands.
        if !matches!(target, HoverTarget::Unreadable) {
            self.overlay_reveal
                .set_pointer_blocked(matches!(target, HoverTarget::ForeignWindow));
        }
        match target {
            HoverTarget::Unreadable => false,
            HoverTarget::EmptyDesktop => false,
            HoverTarget::ForeignWindow => self.retract_slot_handle_hovered(),
            HoverTarget::Hovered(window_id) => {
                if self.slot_handle_hovered == Some(window_id) {
                    return false;
                }
                self.slot_handle_hovered = Some(window_id);
                true
            }
        }
    }

    /// The pointer rests on a window that is not a tiled leaf: retract the
    /// bar now instead of letting it linger over that window for the exit
    /// delay. Returns whether the presented bar must be re-delivered.
    fn retract_slot_handle_hovered(&mut self) -> bool {
        // The bar retracts on the spot: dropping the hover target makes the
        // next placement the focused Slot's, and the caller's re-delivery with
        // a reset reveal context is what makes the bar disappear now instead
        // of after the exit delay.
        // The bar retracts on the spot, not after the exit lag: the window
        // under the pointer owns the judgement (ADR-0043 §2), so the Slot
        // member's verdict and geometry drop now.
        self.overlay_reveal.reset_slot();
        self.slot_handle_hovered.take().is_some()
    }

    fn slot_handle_hover_target(&self, point: Point) -> HoverTarget {
        let Some(space) = self.spaces.current_space() else {
            return HoverTarget::EmptyDesktop;
        };
        // A maximizing Space parks every neighbour: the layout the pointer
        // points at is not the layout the screen shows.
        if self.space_is_maximizing(space) {
            return HoverTarget::EmptyDesktop;
        }
        let Some(display) = self.target_display() else {
            return HoverTarget::EmptyDesktop;
        };
        let Some(view) = self.spaces.current_view() else {
            return HoverTarget::EmptyDesktop;
        };
        let windows = match self.desktop.window_hit_test_order() {
            Ok(windows) => windows,
            // A failed enumeration is not evidence that the pointer left, so
            // the previous target survives. The read failure itself is already
            // reported once per episode by the visible-difference refresh
            // (`overlay reveal visibility unreadable`), which reads the same
            // port on every recompute trigger; reporting it again here would
            // double the diagnostic for one outage.
            Err(_) => return HoverTarget::Unreadable,
        };
        let tree = view.spine_tree();
        let own_process = ProcessId(std::process::id() as i32);
        if let Some(window_id) = spool_domain::hovered_tiled_window(
            &tree,
            display.visible_frame,
            InteractionPresentationSpec::default(),
            point,
            &windows,
            own_process,
        ) {
            return HoverTarget::Hovered(legacy_logical_to_surface(window_id));
        }
        // No tiled Slot: tell "the pointer is over nothing of ours" (the bar
        // may stay for the exit debounce) from "the pointer is over a window
        // that must never carry a bar" (retract now).
        let frontmost = windows
            .iter()
            .filter(|window| window.is_on_screen && window.pid != own_process)
            .find(|window| {
                window
                    .cg_bounds
                    .is_some_and(|bounds| bounds.contains(point))
            });
        // A tiled leaf under the pointer without a hit is a stale fact (the
        // window moved after the layout pass); treat it as the desktop, not
        // as a window that must retract the bar.
        match frontmost {
            Some(_) => HoverTarget::ForeignWindow,
            None => HoverTarget::EmptyDesktop,
        }
    }

    /// The tiled Slot the handle currently follows, when the pointer resolved
    /// one. `None` falls back to the focused Slot.
    pub(in crate::engine_host) const fn slot_handle_hovered(&self) -> Option<WindowId> {
        self.slot_handle_hovered
    }
}
