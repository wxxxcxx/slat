//! Rescue and graceful-restore IO orchestration shared by the daemon and
//! system probe.
//!
//! The pure geometry, constants, and result/group types live in
//! `slat-core::restore`; this module only keeps the port-carrying services.

mod core;
mod diagnostics;
mod parallel;
mod service;
mod standalone;
#[cfg(test)]
mod tests;

pub use parallel::ParallelRestoreService;
pub use service::RestoreService;
