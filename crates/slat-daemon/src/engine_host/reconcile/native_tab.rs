//! Appeared-window interception for native tab handovers.
//!
//! A native tab switch presents the same tab in a new surface carrying the
//! same transient `AXTabGroup` token. Rebinding the existing logical window
//! before registering the surface keeps the slot, its width ratio and the
//! chain order intact, and aligns the new surface to the existing slot target.

use super::*;
use slat_platform_api::legacy::LayoutMemoryExt;
use slat_platform_api::legacy::{LogicalWindowId, SurfaceId};

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Attempt to handle an appeared surface as a native tab handover.
    ///
    /// Returns `true` when the surface was rebound to an existing logical
    /// window, so the caller must not register a new window or insert a slot.
    pub(super) fn try_rebind_appeared_tab_surface(
        &mut self,
        read: &slat_platform_api::legacy::LiveWindowRead,
        space: SpaceId,
        display: &DisplayInfo,
        window_id: WindowId,
    ) -> bool {
        let Some(tab_group_hash) = read.live.tab_group_hash else {
            return false;
        };
        let pid = read.live.window.pid;
        let Some(logical) = self
            .identity
            .find_unique_by_tab_group(pid, tab_group_hash, window_id)
        else {
            return false;
        };
        if !self.tab_old_surface_is_gone_or_offscreen(logical, window_id) {
            return false;
        }
        let old = self.rebind_native_tab_surface(
            logical,
            window_id,
            Some(tab_group_hash),
            Instant::now(),
        );
        if old.is_none() {
            return false;
        }
        if read.live.is_layout_writable() && read.live.has_accessibility_facts() {
            let is_proxy = self.standins.presented(logical).is_some()
                || self
                    .spaces
                    .layout_memory_for_space(space)
                    .is_some_and(|memory| memory.has_standin_proxy(logical));
            if !is_proxy {
                if let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space)) {
                    memory.forget(logical);
                    memory.record_window_facts(logical, read.limits, read.live.frame);
                }
                let _ = self.apply_tiling_layout_for_space(
                    Some(space),
                    display,
                    super::super::layout::LayoutFactSource::Cached { interactive: false },
                    slat_platform_api::legacy::PassOrigin::Command,
                    slat_platform_api::legacy::SpaceVisibility::Visible,
                    &BTreeSet::new(),
                );
            }
        }
        true
    }

    /// Whether the old surface of a native tab handover has already left the
    /// screen, so the appeared fast path may rebind it.
    fn tab_old_surface_is_gone_or_offscreen(
        &self,
        logical: LogicalWindowId,
        new_surface: SurfaceId,
    ) -> bool {
        let Some(old_surface) = self.active_surface(logical) else {
            return true;
        };
        if old_surface == new_surface {
            return false;
        }
        match self.desktop.live_window_read_now(old_surface) {
            Ok(Some(old)) => !old.live.window.is_on_screen,
            Ok(None) => true,
            Err(_) => false,
        }
    }
}
