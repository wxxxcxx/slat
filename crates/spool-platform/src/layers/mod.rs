//! Machine-checkable three-layer invariants (ADR-0038).
//!
//! The model states three facts that used to be checked by eye: at rest the
//! Overlay draws nothing, the Underlay draws exactly its current resident
//! members, and a `Hidden` proxy is absent from every presentation and click
//! fact. [`layer_violations`] takes the presenters' public facts and names every
//! rule a set breaks, so a deterministic test can feed synthetic facts and the
//! system probe can feed live ones. Nothing here reads AppKit.

mod checks;
#[cfg(test)]
mod tests;
mod types;

pub use checks::layer_violations;
pub use types::{ExpectedMembers, LayerFacts, LayerRule, LayerViolation, SpaceLayerFacts};
