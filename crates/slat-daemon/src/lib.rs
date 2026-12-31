#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Slat daemon lifecycle and main-thread orchestration.

#![forbid(unsafe_code)]

mod assembly;
mod debug_seam;
mod engine_host;
mod engine_loop;
mod hotkey_router;
mod identity;
#[cfg(test)]
pub(crate) mod test_support_ids {
    //! Test-fixture helpers for constructing logical ids. Production code
    //! translates exclusively through `WindowIdentityRegistry`.
    use slat_domain::{LogicalWindowId, WindowId};

    pub(crate) fn legacy_surface_to_logical(id: WindowId) -> LogicalWindowId {
        LogicalWindowId(u64::from(id.0))
    }

    pub(crate) fn legacy_logical_to_surface(id: LogicalWindowId) -> WindowId {
        WindowId(u32::try_from(id.0).unwrap_or(u32::MAX))
    }
}
mod lifecycle;
mod profile_store;
mod rpc;
#[cfg_attr(not(test), allow(dead_code))]
// Semantic core pipeline bridging PlatformEventConverger -> CoreMachine -> PlatformEffectExecutor
mod semantic;
mod snapshot_worker;
mod standin_host;
#[cfg(test)]
mod tests;

pub use assembly::{
    MainDispatch, ObservationSources, PlatformAssembly, StandInHostInit, UiPresenters,
};
pub(crate) use rpc::{
    DIRECTIONAL_HOTKEY_OPERATION, RATIO_CYCLE_OPERATION, RATIO_GROW_OPERATION,
    RATIO_SHRINK_OPERATION,
};
use std::path::PathBuf;

#[derive(Clone)]
pub struct LifecycleConfig {
    pub socket_path: PathBuf,
    pub log_path: PathBuf,
    pub version: String,
}

impl LifecycleConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        log_path: impl Into<PathBuf>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            socket_path: socket_path.into(),
            log_path: log_path.into(),
            version: version.into(),
        }
    }
}

pub fn run<A: PlatformAssembly>(config: LifecycleConfig, assembly: A) -> Result<(), String> {
    lifecycle::run(config, assembly)
}
