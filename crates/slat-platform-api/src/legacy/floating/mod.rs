//! Floating-layer membership, ordering, and classification.

mod classifier;
#[cfg(test)]
mod tests;

pub use classifier::{
    FloatingClassificationCache, MaximizeWindowDisposition, WindowClass, WindowClassifier,
    WindowFacts, is_non_standard_window, maximize_window_disposition,
};
