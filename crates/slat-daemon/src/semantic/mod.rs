//! Semantic vertical slice bridging platform event convergence, the pure
//! `slat-core::CoreMachine`, and full-target `Effect::Place` execution over
//! ADR-0047 stand-in flights and three-state rendering.

mod action_effects;
#[cfg(test)]
mod action_tests;
mod converger;
mod executor;
mod identity_adapters;
mod pipeline;
mod space_effects;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod world_facts_tests;

#[allow(unused_imports)] // re-exported for semantic pipeline tests and host integration
pub(crate) use converger::{EchoCheck, PlatformEventConverger};
#[allow(unused_imports)]
pub(crate) use executor::{EffectExecutionSummary, PlatformEffectExecutor};
#[allow(unused_imports)]
pub(crate) use pipeline::{SemanticExecutionContext, SemanticTilingPipeline};
