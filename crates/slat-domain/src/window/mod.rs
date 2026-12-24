//! Read-only window facts and the capability-layer filtering rules.

mod facts;
mod filter;
mod limits;
#[cfg(test)]
mod tests;

pub use facts::{LiveWindow, Window, WindowSnapshot};
pub use filter::{WindowFilterOptions, contains_point};
pub use limits::{WindowLimits, WindowLimitsAvailability, fill_missing_sizes};
