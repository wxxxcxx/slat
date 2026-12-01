//! Private WindowServer input shape for the BelowNormal Underlay panel.
//!
//! One panel per Space receives clicks only on its interactive handles; every
//! other pixel, and every handle pixel a normal window covers, has to reach the
//! application below. AppKit has no public per-region mouse shape, so this
//! module wraps the private `SLSSetWindowEventShape` plus the CoreGraphics
//! region constructors. The capability is probed once, verified with a real hit
//! test, and fails closed: an unavailable or misbehaving symbol never produces
//! a window that could eat a click.
//!
//! [`ShapeModel`] holds the freeze rules as plain data;
//! `super::interaction_input::ShapeState` is the only part that touches a
//! window number.

mod model;
mod skylight;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use model::window_local_rects;
pub(crate) use model::{ShapeModel, appkit_layer_rect, window_local_rect};
#[allow(unused_imports)]
pub(crate) use skylight::{
    apply, apply_to_window, ensure_supported, ensure_supported_with_diagnostics,
    ensure_supported_with_diagnostics_or_none,
};
