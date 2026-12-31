//! Main-thread owner of stand-in windows, background snapshot generations,
//! and Stand-In Space Reconcile.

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
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub(crate) use host::{StandInHost, StandInHostPorts};
pub(crate) use port::StandInPresenterBridge;
#[cfg(test)]
pub(crate) use runtime::SnapshotRuntime;
pub(crate) use slat_platform_api::{
    BackgroundPresentationGate, ParkingSuppressionOwner, StandInHostPort, StandInTeardown,
};
