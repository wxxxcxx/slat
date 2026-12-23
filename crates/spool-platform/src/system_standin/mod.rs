//! AppKit implementation of the StandInPresenter engine port.

mod chrome;
mod fade;
mod helpers;
mod picture;
mod port;
mod presenter;
mod snapshot_buffer;
mod space_move;
#[cfg(test)]
mod tests;
mod types;

pub use presenter::SystemStandInPresenter;
pub use types::{StandInBadgeAttributes, StandInBandAttributes, StandInWindowAttributes};
