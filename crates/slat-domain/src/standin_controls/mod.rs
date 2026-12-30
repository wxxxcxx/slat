//! Stand-in control capabilities, actions, and pure control geometry.
//!
//! The stand-in window is plain Slat content: nothing here talks to AppKit.
//! The daemon decides capabilities and actions; the Apple adapter turns the
//! rectangles and tokens from [`crate::presentation`] into layers.

mod layout;
#[cfg(test)]
mod tests;
mod types;

pub use layout::{standin_control_band, standin_control_cluster, standin_control_plateau_size};
pub use slat_platform_api::{ControlAvailability, StandInControl, StandInControlCapabilities};
pub use types::{
    StandInControlAction, StandInControlClusterLayout, StandInControlState,
    StandInControlsPresentation,
};
