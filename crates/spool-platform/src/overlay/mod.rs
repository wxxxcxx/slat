//! The transient feedback overlay for one Space.
//!
//! One borderless non-activating panel covers the Space's owner display. It
//! carries pure-drawing, transient feedback (drag outlines and the split
//! resize highlight), the Slot Drag Handle (ADR-0043, ticket 02) and the Split
//! Dividers (ADR-0045): both handle kinds are resident members the daemon's
//! reveal state machines show and hide, and while either is revealed the panel
//! installs the private input shape over the union of their visible rectangles
//! — every other pixel, and every pixel while nothing is revealed, passes
//! through to the application below.
//!
//! The resident bands stay in the Underlay panel (ADR-0038), which is now
//! permanently click-through: a divider drawn below normal windows lost its
//! clicks to the neighbouring window's resize edge, so ADR-0045 moved both the
//! line and its shape up here. `overlay::place_layer` and `SpaceAffinity` stay
//! here because both presenters share the same geometry funnel and Space
//! binding rules.
//!
//! Decorations track the pointer, so every layer frame is written through
//! `place_layer`, which disables Core Animation's implicit animation. A bare
//! `setFrame` would make each outline trail the pointer by a quarter second
//! instead of landing in the current frame.

mod affinity;
mod divider;
mod divider_paint;
mod facts;
mod feedback;
mod focus_ring;
mod layout;
mod panel;
mod split;
mod surface;
mod swap_badge;
#[cfg(test)]
mod tests;
mod window;

#[allow(unused_imports)]
pub(crate) use affinity::{
    AffinityVerdict, SpaceAffinity, visible_space_set, visible_spaces, window_spaces,
};
pub use facts::{
    OverlayLayerFacts, OverlayPanelFacts, OverlaySlotHandleFacts, OverlaySplitDividerFacts,
};
pub(crate) use panel::{engine_layer_frame, place_layer, without_implicit_animations};
pub(crate) use window::OverlayWindow;
