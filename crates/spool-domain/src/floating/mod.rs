//! Floating-layer membership, ordering, and classification.

mod classifier;
mod layer;
#[cfg(test)]
mod tests;

pub use classifier::{
    MaximizeWindowDisposition, WindowClass, WindowClassifier, WindowFacts,
    maximize_window_disposition,
};
pub use layer::FloatingLayer;
