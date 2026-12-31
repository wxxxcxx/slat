//! Direct restore/shutdown writer policy: bypass desired-state capture.

use super::{WriterChain, WriterPolicy, surface_for};
use crate::identity::WindowIdentityRegistry;
use slat_platform_api::legacy::{WindowId, WindowWriteError, WindowWriting, WriteIntent};

/// Restore/shutdown policy: bypass desired-state capture so the restore
/// readback observes the actual platform write.
pub(in crate::engine_host) struct DirectPolicy;

impl<W: WindowWriting> WriterPolicy<W> for DirectPolicy {
    fn write(
        &self,
        inner: &W,
        identity: Option<&WindowIdentityRegistry>,
        window_id: WindowId,
        intent: WriteIntent,
    ) -> Result<(), WindowWriteError> {
        let Some(surface) = surface_for(identity, window_id) else {
            return Err(WindowWriteError::WindowNotFound(window_id));
        };
        inner.write_direct(surface, intent)
    }
}

impl<'a, W: WindowWriting> WriterChain<'a, W, DirectPolicy> {
    pub(in crate::engine_host) fn direct(
        inner: &'a W,
        identity: &'a WindowIdentityRegistry,
    ) -> Self {
        Self {
            inner,
            identity: Some(identity),
            policy: DirectPolicy,
        }
    }
}

/// Restore writer: registry translation that bypasses desired-state capture.
pub(in crate::engine_host) fn direct_registry_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
) -> WriterChain<'a, W, DirectPolicy> {
    WriterChain::direct(writer, identity)
}
