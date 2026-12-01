//! The Spool Container Tree and its dwindle/layout mutations.

mod focus;
mod mutations;
mod node;
mod state;
#[cfg(test)]
mod tests;

pub use node::{ContainerNode, SplitOrientation};
pub use state::ContainerTree;
