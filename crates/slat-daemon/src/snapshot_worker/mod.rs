//! Background snapshot sizing and capture.

mod refresh;
#[cfg(test)]
mod tests;
mod types;
mod worker;

#[cfg(test)]
use refresh::{finish_resize, refresh_target};
#[cfg(test)]
use types::RefreshTarget;
pub(crate) use types::{ResizeCompletion, SnapshotWorkerEvent};
pub(crate) use worker::ThreadedSnapshotWorker;
