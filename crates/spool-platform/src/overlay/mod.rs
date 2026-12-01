//! The transient feedback overlay for one Space.
//!
//! One borderless non-activating panel covers the Space's owner display. It
//! carries pure-drawing, transient feedback (drag outlines and the split
//! resize highlight) plus the Slot Drag Handle (ADR-0043, ticket 02): the
//! handle is a resident layer the daemon's reveal state machine shows and
//! hides, and while it is revealed the panel installs the private input shape
//! over the handle's visible rectangles — every other pixel, and every pixel
//! while the handle is hidden, passes through to the application below.
//! Split Handles and the resident bands stay in the Underlay panel
//! (ADR-0038); `overlay::place_layer` and `SpaceAffinity` stay here because
//! both presenters share the same geometry funnel and Space-binding rules.
//!
//! Decorations track the pointer, so every layer frame is written through
//! `place_layer`, which disables Core Animation's implicit animation. A bare
//! `setFrame` would make each outline trail the pointer by a quarter second
//! instead of landing in the current frame.

mod affinity;
mod facts;
mod feedback;
mod panel;
mod surface;
#[cfg(test)]
mod tests;
mod window;

#[allow(unused_imports)]
pub(crate) use affinity::{
    AffinityVerdict, SpaceAffinity, visible_space_set, visible_spaces, window_spaces,
};
pub use facts::{OverlayLayerFacts, OverlayPanelFacts, OverlaySlotHandleFacts};
pub(crate) use panel::place_layer;
pub(crate) use window::OverlayWindow;
