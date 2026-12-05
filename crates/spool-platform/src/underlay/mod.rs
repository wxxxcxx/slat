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
//! Material: a panel cannot host one `NSVisualEffectView` per layer, but the
//! only band state that paints a material is `Focus`, and a Space has at most
//! one focus surface. The panel therefore keeps at most one effect view as a
//! movable subview and moves it with the focus band; every other band is a
//! plain `CALayer`. The blur, border and corner radius are the same AppKit
//! objects the per-window adapter used, so the merged form does not change the
//! focus band's appearance.
//!
//! A panel's Space is fixed by whichever Space is frontmost when it first
//! orders in, and re-ordering never rebinds it (ADR-0024). Every order-in here
//! therefore goes through [`SpaceAffinity`]: only while the panel's own Space
//! is visible, with a deferred read that destroys a panel found on another
//! Space instead of reusing it.

mod divider;
mod lifecycle;
mod panel;
mod plan;
mod presenter;
#[cfg(test)]
mod tests;
mod types;

pub use presenter::SystemUnderlay;
pub use types::{UnderlayLayerFacts, UnderlayPanelAttributes};
