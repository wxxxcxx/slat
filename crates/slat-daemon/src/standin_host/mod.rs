//! Main-thread owner of stand-in windows, background snapshot generations,
//! and Stand-In Space Reconcile.

mod background;
mod events;
mod host;
mod parking_lease;
mod presenter;
mod runtime;
mod snapshot_coordinator;
mod space;
mod space_rebuild;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

pub(crate) use background::BackgroundPresentationGate;
pub(crate) use host::{StandInHost, StandInHostPorts, StandInTeardown};
pub(crate) use parking_lease::ParkingSuppressionOwner;
#[cfg(test)]
pub(crate) use runtime::SnapshotRuntime;
