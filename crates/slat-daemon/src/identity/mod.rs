//! The single boundary translator between OS surface identity and logical
//! window identity.
//!
//! `slat-domain` reasons about stable [`LogicalWindowId`] values while OS
//! facing ports use [`SurfaceId`] (`CGWindowID`). Everything in the daemon
//! that converts between the two does so through this registry; no other
//! module may assume the two IDs are numerically related.

mod handover;
pub(crate) use handover::{SpaceHandover, SpaceHandoverTracker};
#[cfg(test)]
mod handover_tests;

use slat_platform_api::PlatformWindow;
use slat_platform_api::legacy::{LogicalWindowId, ProcessId, SurfaceId};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The current surface binding for one logical window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogicalWindowBinding {
    pub active_surface: SurfaceId,
    pub pid: ProcessId,
    pub tab_group_hash: Option<u64>,
}

/// A surface that was replaced on a logical window and retired from active use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetiredSurface {
    pub logical_id: LogicalWindowId,
    pub retired_at: Instant,
}

/// Bidirectional `LogicalWindowId <-> SurfaceId` mapping plus retired surfaces.
#[derive(Debug, Clone)]
pub(crate) struct WindowIdentityRegistry {
    next_id: u64,
    by_logical: BTreeMap<LogicalWindowId, LogicalWindowBinding>,
    by_surface: BTreeMap<SurfaceId, LogicalWindowId>,
    retired_surfaces: BTreeMap<SurfaceId, RetiredSurface>,
    /// Opaque platform handles handed to the engine. The registry is the sole
    /// translator between `PlatformWindow` and the daemon's surfaces/logical
    /// ids; the engine never sees `LogicalWindowId`.
    platform_by_surface: BTreeMap<SurfaceId, PlatformWindow>,
    surface_by_platform: BTreeMap<PlatformWindow, SurfaceId>,
    generations_by_surface: BTreeMap<SurfaceId, u32>,
}

impl WindowIdentityRegistry {
    pub(crate) fn new() -> Self {
        Self {
            next_id: 1,
            by_logical: BTreeMap::new(),
            by_surface: BTreeMap::new(),
            retired_surfaces: BTreeMap::new(),
            platform_by_surface: BTreeMap::new(),
            surface_by_platform: BTreeMap::new(),
            generations_by_surface: BTreeMap::new(),
        }
    }

    /// Return the logical window bound to `surface`, or allocate a new one.
    pub(crate) fn resolve_or_register(
        &mut self,
        surface: SurfaceId,
        pid: ProcessId,
    ) -> LogicalWindowId {
        if let Some(logical_id) = self.by_surface.get(&surface).copied() {
            if let Some(binding) = self.by_logical.get_mut(&logical_id)
                && binding.pid == ProcessId(0)
                && pid != ProcessId(0)
            {
                binding.pid = pid;
            }
            return logical_id;
        }
        let logical_id = LogicalWindowId(self.next_id);
        self.next_id += 1;
        self.by_logical.insert(
            logical_id,
            LogicalWindowBinding {
                active_surface: surface,
                pid,
                tab_group_hash: None,
            },
        );
        self.by_surface.insert(surface, logical_id);
        self.retired_surfaces.remove(&surface);
        self.register_platform_handle(surface);
        logical_id
    }

    fn register_platform_handle(&mut self, surface: SurfaceId) {
        if self.platform_by_surface.contains_key(&surface) {
            return;
        }
        let generation = self
            .generations_by_surface
            .get(&surface)
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        self.generations_by_surface.insert(surface, generation);
        let handle = PlatformWindow::from_raw_parts(u64::from(surface.0), generation);
        self.platform_by_surface.insert(surface, handle);
        self.surface_by_platform.insert(handle, surface);
    }

    /// The opaque platform handle for `surface`; a surface never registered
    /// still gets a deterministic fallback handle so legacy test fixtures
    /// keep translating through this one place.
    pub(crate) fn platform_window(&self, surface: SurfaceId) -> PlatformWindow {
        self.platform_by_surface
            .get(&surface)
            .copied()
            .unwrap_or_else(|| PlatformWindow::from_raw_parts(u64::from(surface.0), 0))
    }

    /// The surface behind a platform handle, if any.
    #[cfg(test)]
    pub(crate) fn surface_for_platform_window(&self, handle: PlatformWindow) -> Option<SurfaceId> {
        self.surface_by_platform.get(&handle).copied().or_else(|| {
            u32::try_from(handle.raw())
                .ok()
                .map(slat_platform_api::legacy::WindowId)
        })
    }

    /// Test fixture registry seeding: existing engine tests construct their
    /// logical fixtures with the same numeric values as the synthetic surface
    /// ids, so the test harness preserves that pairing while production uses
    /// sequential allocation through [`Self::resolve_or_register`].
    #[cfg(test)]
    pub(crate) fn resolve_or_register_for_engine_test(
        &mut self,
        surface: SurfaceId,
        pid: ProcessId,
    ) -> LogicalWindowId {
        if let Some(logical_id) = self.by_surface.get(&surface).copied() {
            return logical_id;
        }
        let logical_id = LogicalWindowId(u64::from(surface.0));
        if self.by_logical.contains_key(&logical_id) {
            return self.resolve_or_register(surface, pid);
        }
        self.next_id = self.next_id.max(logical_id.0.saturating_add(1));
        self.by_logical.insert(
            logical_id,
            LogicalWindowBinding {
                active_surface: surface,
                pid,
                tab_group_hash: None,
            },
        );
        self.by_surface.insert(surface, logical_id);
        self.retired_surfaces.remove(&surface);
        self.register_platform_handle(surface);
        logical_id
    }

    pub(crate) fn logical_id_for_surface(&self, surface: SurfaceId) -> Option<LogicalWindowId> {
        self.by_surface.get(&surface).copied()
    }

    pub(crate) fn active_surface(&self, logical_id: LogicalWindowId) -> Option<SurfaceId> {
        self.by_logical
            .get(&logical_id)
            .map(|binding| binding.active_surface)
    }

    #[allow(dead_code)] // consumed by Ticket 03/04 handover and registry unit tests
    pub(crate) fn binding(&self, logical_id: LogicalWindowId) -> Option<&LogicalWindowBinding> {
        self.by_logical.get(&logical_id)
    }

    pub(crate) fn update_tab_group_hash(
        &mut self,
        logical_id: LogicalWindowId,
        tab_group_hash: Option<u64>,
    ) {
        if let Some(binding) = self.by_logical.get_mut(&logical_id) {
            binding.tab_group_hash = tab_group_hash;
        }
    }

    /// Find the single other logical window of `pid` currently carrying the
    /// same transient `AXTabGroup` token.
    ///
    /// Native tabs share one token across every surface the app presents for
    /// that tab group. More than one match (or none) is ambiguous, so the
    /// caller must not merge on it.
    pub(crate) fn find_unique_by_tab_group(
        &self,
        pid: ProcessId,
        tab_group_hash: u64,
        exclude_surface: SurfaceId,
    ) -> Option<LogicalWindowId> {
        let mut matches = self.by_logical.iter().filter_map(|(logical_id, binding)| {
            (binding.pid == pid
                && binding.tab_group_hash == Some(tab_group_hash)
                && binding.active_surface != exclude_surface)
                .then_some(*logical_id)
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    /// Move a logical window onto a new active surface, retiring the old one.
    ///
    /// Returns the previous surface when the binding actually moved.
    pub(crate) fn rebind_surface(
        &mut self,
        logical_id: LogicalWindowId,
        new_surface: SurfaceId,
        now: Instant,
    ) -> Option<SurfaceId> {
        let binding = self.by_logical.get_mut(&logical_id)?;
        let old_surface = binding.active_surface;
        if old_surface == new_surface {
            return None;
        }
        self.by_surface.remove(&old_surface);
        self.retired_surfaces.insert(
            old_surface,
            RetiredSurface {
                logical_id,
                retired_at: now,
            },
        );
        binding.active_surface = new_surface;
        self.by_surface.insert(new_surface, logical_id);
        self.retired_surfaces.remove(&new_surface);
        self.register_platform_handle(new_surface);
        Some(old_surface)
    }

    pub(crate) fn is_retired_surface(&self, surface: SurfaceId) -> bool {
        self.retired_surfaces.contains_key(&surface)
    }

    #[allow(dead_code)] // consumed by Ticket 03/04 handover and registry unit tests
    pub(crate) fn retired_logical_id(&self, surface: SurfaceId) -> Option<LogicalWindowId> {
        self.retired_surfaces
            .get(&surface)
            .map(|retired| retired.logical_id)
    }

    /// Remove a logical window and every mapping/retired entry associated with it.
    pub(crate) fn remove_logical(
        &mut self,
        logical_id: LogicalWindowId,
    ) -> Option<LogicalWindowBinding> {
        let binding = self.by_logical.remove(&logical_id)?;
        if self.by_surface.get(&binding.active_surface) == Some(&logical_id) {
            self.by_surface.remove(&binding.active_surface);
        }
        self.retired_surfaces
            .retain(|_, retired| retired.logical_id != logical_id);
        Some(binding)
    }

    /// Drop retired surfaces older than `ttl`.
    pub(crate) fn purge_expired_retired(&mut self, now: Instant, ttl: Duration) {
        self.retired_surfaces
            .retain(|_, retired| now.saturating_duration_since(retired.retired_at) < ttl);
    }

    /// The earliest instant at which a retired surface reaches `ttl`.
    pub(crate) fn next_retired_deadline(&self, ttl: Duration) -> Option<Instant> {
        self.retired_surfaces
            .values()
            .map(|retired| retired.retired_at + ttl)
            .min()
    }
}

impl Default for WindowIdentityRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
