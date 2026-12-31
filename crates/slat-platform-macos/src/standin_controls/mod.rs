//! AppKit drawing for the stand-in controls and their hover band.
//!
//! Everything in this module consumes `slat_platform_api::legacy::presentation` tokens; it
//! never invents sizes, colours, or timings. The band is built from the
//! stand-in's own snapshot: a downsampled copy of its top-left corner plus a
//! two-dimensional alpha ramp in a neutral veil. That is the recipe the
//! research prototype proved hides the snapshot's baked-in traffic lights
//! without a per-frame window-server filter.

pub(crate) mod band;
pub(crate) mod geometry;
mod layers;
pub(crate) mod layout;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod tests;

pub(crate) use layers::StandInControlLayers;
