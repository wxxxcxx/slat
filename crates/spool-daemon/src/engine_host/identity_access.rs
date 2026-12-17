//! Engine-host accessors over the single [`WindowIdentityRegistry`].

use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Resolve an OS surface to its logical window, registering it on first
    /// sight with the owning process.
    pub(in crate::engine_host) fn resolve_surface(
        &mut self,
        surface: SurfaceId,
        pid: ProcessId,
    ) -> LogicalWindowId {
        #[cfg(test)]
        let logical = self
            .identity
            .resolve_or_register_for_engine_test(surface, pid);
        #[cfg(not(test))]
        let logical = self.identity.resolve_or_register(surface, pid);
        self.standins.bind_identity(logical, surface);
        logical
    }

    /// Resolve a surface that may already have been registered; a previously
    /// unknown surface is registered without an owning process.
    pub(in crate::engine_host) fn resolve_surface_unowned(
        &mut self,
        surface: SurfaceId,
    ) -> LogicalWindowId {
        #[cfg(test)]
        let logical = self
            .identity
            .resolve_or_register_for_engine_test(surface, ProcessId(0));
        #[cfg(not(test))]
        let logical = self.identity.resolve_or_register(surface, ProcessId(0));
        self.standins.bind_identity(logical, surface);
        logical
    }

    /// The logical window currently bound to a surface, if any.
    pub(in crate::engine_host) fn logical_for_surface(
        &self,
        surface: SurfaceId,
    ) -> Option<LogicalWindowId> {
        if let Some(logical) = self.identity.logical_id_for_surface(surface) {
            return Some(logical);
        }
        #[cfg(test)]
        {
            Some(LogicalWindowId(u64::from(surface.0)))
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    /// The active OS surface for a logical window, if still bound.
    pub(in crate::engine_host) fn active_surface(
        &self,
        logical: LogicalWindowId,
    ) -> Option<SurfaceId> {
        if let Some(surface) = self.identity.active_surface(logical) {
            return Some(surface);
        }
        #[cfg(test)]
        {
            u32::try_from(logical.0).ok().map(WindowId)
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    /// A copy of a platform live-window record carrying the logical id in the
    /// surface field, for the domain calls whose boundary still speaks the
    /// Ticket 01 encoded form. The real record is never mutated.
    pub(in crate::engine_host) fn encoded_live_window(
        &self,
        live: &spool_domain::LiveWindow,
    ) -> Option<spool_domain::LiveWindow> {
        let logical = self.identity.logical_id_for_surface(live.id())?;
        let encoded = u32::try_from(logical.0).ok()?;
        let mut clone = live.clone();
        clone.window.id = WindowId(encoded);
        Some(clone)
    }

    /// Release the binding of a logical window that left every Known Space.
    pub(in crate::engine_host) fn forget_closed_identity(&mut self, logical: LogicalWindowId) {
        if self.identity.remove_logical(logical).is_some() {
            self.standins.unbind_identity(logical);
        }
    }

    /// The diagnostic label for a logical window: its active `CGWindowID`
    /// when bound, otherwise its logical id. Never used by the IPC boundary.
    pub(in crate::engine_host) fn window_label(&self, logical: LogicalWindowId) -> u64 {
        self.identity
            .active_surface(logical)
            .map_or(logical.0, |surface| u64::from(surface.0))
    }
}
