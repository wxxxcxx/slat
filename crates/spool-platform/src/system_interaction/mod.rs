//! Per-Space Floating Overlay adapter: transient feedback, the two handle
//! kinds and the cursor.
//!
//! The Overlay panel carries pure-drawing transient feedback (drag outlines,
//! the split resize highlight), the resident Slot Drag Handle (ADR-0043,
//! ticket 02) and the Split Dividers (ADR-0045): the daemon's reveal state
//! machines decide when a member shows, and while any member shows the panel
//! installs the private input shape over the union of their visible
//! rectangles. It installs no shape at any other time, so idle is fully
//! click-through. The resident bands stay in the Underlay panel (ADR-0038),
//! which is permanently click-through. All Apple objects stay in this crate.

mod lifecycle;
mod presenter;
mod types;

pub use presenter::SystemInteraction;
pub use types::InteractionWindowAttributes;
