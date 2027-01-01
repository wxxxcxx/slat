//! The Slat Container Tree and its dwindle/layout mutations.

mod focus;
mod mutations;
mod node;
mod state;
#[cfg(test)]
mod tests;

pub use node::ContainerNode;
pub use state::ContainerTree;
