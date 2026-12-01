//! AppKit/ApplicationServices push observation adapters.

mod ax;
mod observer;
mod proactive;
#[cfg(test)]
mod proactive_scope_tests;
mod shared;
#[cfg(test)]
mod tests;
mod worker;

pub use observer::SystemWindowObserver;
#[allow(unused_imports)]
pub(crate) use proactive::MAX_PROACTIVE_APPLICATIONS;
