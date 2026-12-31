//! Implementation-package owner of stand-in windows, background snapshot
//! generations, and Stand-In Space Reconcile.

mod background;
mod events;
mod host;
mod parking_lease;
mod port;
mod presenter;
mod runtime;
mod snapshot_coordinator;
mod space;
mod space_rebuild;
mod test_support;
#[cfg(test)]
mod tests;

pub use host::{StandInHost, StandInHostPorts};
pub use port::StandInPresenterBridge;
