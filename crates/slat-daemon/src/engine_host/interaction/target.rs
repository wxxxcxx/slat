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
use slat_platform_api::legacy::{
    DiagnosticsReporting, DisplayInfo, InteractionPresentationSpec, LogicalWindowId, Point,
    ProcessId, Window, WindowWriting,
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
    Hovered(LogicalWindowId),
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: crate::engine_host::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Resolve the tiled Slot under the pointer and adopt it as the handle's
    /// source. Returns whether the presented bar must be re-delivered.
    pub(in crate::engine_host) fn refresh_slot_handle_hovered(&mut self, point: Point) -> bool {
        let display = if self.slot_hover_has_display_context() {
            self.target_display()
        } else {
            None
        };
        self.refresh_slot_handle_hovered_on(point, display.as_ref())
    }

    /// The current Space when a hover target could exist: a maximizing Space
    /// or a Space with no view has nothing to resolve.
    fn hoverable_space(&self) -> Option<slat_platform_api::legacy::SpaceId> {
        let space = self.spaces.current_space()?;
        if self.space_is_maximizing(space) || self.spaces.current_view().is_none() {
            return None;
        }
        Some(space)
    }

    /// Whether the hover path has any target to resolve before it needs a
    /// display inventory: no current Space, a maximizing Space or no view all
    /// answer "nothing hovered" without a WindowServer display read.
    pub(in crate::engine_host) fn slot_hover_has_display_context(&self) -> bool {
        self.hoverable_space().is_some()
    }

    /// Refresh the hover target against a display inventory the caller already
    /// read, so one tick never asks the WindowServer twice.
    pub(in crate::engine_host) fn refresh_slot_handle_hovered_on(
        &mut self,
        point: Point,
        display: Option<&DisplayInfo>,
    ) -> bool {
        let target = self.slot_handle_hover_target(point, display);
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

    fn slot_handle_hover_target(&self, point: Point, display: Option<&DisplayInfo>) -> HoverTarget {
        // A maximizing Space parks every neighbour: the layout the pointer
        // points at is not the layout the screen shows.
        if self.hoverable_space().is_none() {
            return HoverTarget::EmptyDesktop;
        }
        let Some(display) = display else {
            return HoverTarget::EmptyDesktop;
        };
        let Some(view) = self.spaces.current_view() else {
            return HoverTarget::EmptyDesktop;
        };
        let tree = view.spine_tree();
        let presentation = InteractionPresentationSpec::default();
        let own_process = ProcessId(std::process::id() as i32);
        let tiled_at = |windows: &[Window]| {
            slat_platform_api::legacy::hovered_tiled_window(
                &tree,
                display.visible_frame,
                presentation,
                point,
                windows,
                own_process,
            )
        };
        // Pure geometry first: an empty window list makes `hovered_tiled_window`
        // answer only from the Slot and handle rects. A pointer outside every
        // Slot, handle and Divider hot zone cannot resolve any target, so skip
        // the full WindowServer hit-test enumeration. The previous target then
        // follows the normal exit debounce (`EmptyDesktop`), exactly like a
        // pointer that left the tiled area.
        let in_slot_geometry = tiled_at(&[]).is_some();
        let in_divider_geometry =
            slat_platform_api::legacy::split_handle_placements(&tree, display.visible_frame)
                .iter()
                .any(|placement| placement.handle_rect.contains(point));
        if !in_slot_geometry && !in_divider_geometry {
            return HoverTarget::EmptyDesktop;
        }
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
        if let Some(window_id) = tiled_at(&windows) {
            return HoverTarget::Hovered(window_id);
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
    pub(in crate::engine_host) const fn slot_handle_hovered(&self) -> Option<LogicalWindowId> {
        self.slot_handle_hovered
    }
}
