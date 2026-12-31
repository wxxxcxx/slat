//! The layout presentation strategy (ADR-0042): one decision point answers,
//! per changed window of a settled pass, how that window is presented —
//! written at once, held for a running animation, or handed to a new one.
//!
//! The contract lives in domain as pure values (ADR-0011); the animation
//! state lives with the daemon implementation. The chosen implementation is
//! evaluated once from configuration at construction time; call sites only
//! report where a pass came from ([`PassOrigin`]), never whether animation
//! is wanted. The visual presentation specs (`crate::legacy::presentation`) are a
//! separate concern.

mod contract;
mod routing;
#[cfg(test)]
mod tests;

pub use contract::{
    CompletionDisposition, InstantPresentation, LandingRequest, LayoutPresentation,
    PresentationBegin, PresentationDecision, StandInFlight,
};
pub use routing::{
    AnimationRoute, LayoutChangeKind, PassFacts, PassOrigin, SpaceVisibility, animation_route,
};
