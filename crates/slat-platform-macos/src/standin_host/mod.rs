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

pub use host::{StandInHost, StandInHostPorts};
pub use port::StandInPresenterBridge;
pub use slat_platform_api::{
    BackgroundPresentationGate, ParkingSuppressionOwner, StandInHostPort, StandInTeardown,
};
