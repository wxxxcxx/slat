//! Implementation-package owner of stand-in windows, background snapshot
//! generations, and Stand-In Space Reconcile.

mod background;
mod controls;
mod controls_refresh;
mod events;
mod host;
mod parking_lease;
mod port;
mod port_bridge;
mod presenter;
mod runtime;
mod snapshot_coordinator;
mod space;
mod space_rebuild;
mod test_support;
#[cfg(test)]
mod tests;

pub use host::{StandInHost, StandInHostPorts};
pub use port_bridge::StandInPresenterBridge;
