//! AppKit Underlay adapter. All Apple objects stay inside this module.
//!
//! One transparent `BelowNormal(1)` panel per Space. Every resident member is
//! a layer inside that panel: backdrop bands and every Split Handle. The Slot
//! Drag Handle is not a member — it is a layer of the Floating Overlay with a
//! hover-gated input shape (ADR-0043, ticket 02). No member owns a child
//! `NSWindow` (ADR-0038). Panels are reused across layout passes and Space
//! switches; only a shrinking Known Space set retires them (ADR-0028).
//!
//! Input: the panel is a borderless non-activating panel, and the private input
//! shape is the static union of the current Space's Split Handle rectangles. A
//! click on a visible handle therefore reaches Spool; every other pixel —
//! including every handle pixel a normal or floating window covers, because the
//! panel sits below them — reaches the application underneath. Bands and
//! outlines never enter the shape. The shape freezes between mouse down and
//! mouse up, so a drag that leaves the handle keeps working.
//!
//! Material: a panel cannot host one `NSVisualEffectView` per layer, so a
//! panel keeps at most one effect view as a movable subview and moves it with
//! the one band that declares a material. No band state declares one today;
//! every band is a plain `CALayer`. The blur, border and corner radius are the
//! same AppKit objects the per-window adapter used.
//!
//! A panel's Space is fixed by whichever Space is frontmost when it first
//! orders in, and re-ordering never rebinds it (ADR-0024). Every order-in here
//! therefore goes through [`SpaceAffinity`]: only while the panel's own Space
//! is visible, with a deferred read that destroys a panel found on another
//! Space instead of reusing it.

mod animate;
mod lifecycle;
mod panel;
mod plan;
mod presenter;
#[cfg(test)]
mod tests;
mod transition;
mod types;

pub use presenter::SystemUnderlay;
pub use types::{UnderlayLayerFacts, UnderlayPanelAttributes};
