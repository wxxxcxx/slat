//! Backdrop state resolution.
//!
//! The backdrop is a status indicator, not a per-window decoration: a surface
//! exists only while its window carries a state. This module turns the engine
//! facts the daemon already owns (Slot Drag, Split Handle drag, Maximize, and
//! maximize) into at most one surface per window plus one split-resize region.

mod surfaces;
#[cfg(test)]
mod tests;

pub use slat_platform_api::{BackdropSurface, BackdropSurfaceKey};
pub use surfaces::{
    BackdropCandidates, BackdropPresenting, BackdropRouting, backdrop_surfaces,
    route_backdrop_surfaces, route_backdrop_surfaces_with, surface_window,
};
