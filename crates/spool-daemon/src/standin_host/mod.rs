//! Main-thread owner of stand-in windows and background snapshot generations.

mod engine;
mod managed;
mod presenter;
mod runtime;
#[cfg(test)]
mod tests;
mod traits;

pub(crate) use managed::ManagedStandIns;
#[cfg(test)]
pub(crate) use runtime::SnapshotRuntime;
pub(crate) use traits::EngineStandIns;
