//! Stand-in presentation and snapshot-target values.

mod landing;
mod presenter;
#[cfg(test)]
mod tests;
mod types;

pub use landing::{StandInLanding, StandInLandingFacts, StandInWrite, stand_in_landing};
pub use presenter::StandInPresenter;
pub use types::{ProxyFacts, ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInMode};
