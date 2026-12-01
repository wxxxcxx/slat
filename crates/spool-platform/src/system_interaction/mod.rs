//! Per-Space Floating Overlay adapter: transient feedback, the Slot Drag
//! Handle and the cursor.
//!
//! The Overlay panel carries pure-drawing transient feedback (drag outlines,
//! the split resize highlight) plus the resident Slot Drag Handle (ADR-0043,
//! ticket 02): the daemon's reveal state machine decides when the handle
//! shows, and while it shows the panel installs the private input shape over
//! the handle's visible rectangles. It installs no shape at any other time,
//! so idle is fully click-through. Split Handles and the resident bands stay
//! in the Underlay panel (ADR-0038). All Apple objects stay in this crate.

mod lifecycle;
mod presenter;
mod types;

pub use presenter::SystemInteraction;
pub use types::InteractionWindowAttributes;
