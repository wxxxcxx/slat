use super::*;
use slat_platform_api::StandInSpaceFacts;
use slat_platform_api::legacy::LayoutMemoryExt;

/// Adapts the domain layout memory to the semantic Stand-In Space Reconcile
/// facts the stand-in host port reads.
struct KnownSpacesFacts<'a>(&'a KnownSpaces);

impl StandInSpaceFacts for KnownSpacesFacts<'_> {
    fn tiling_windows(&self) -> Vec<LogicalWindowId> {
        self.0.tiling_window_ids()
    }

    fn window_space(&self, window: LogicalWindowId) -> Option<slat_platform_api::legacy::SpaceId> {
        self.0.window_space(window)
    }

    fn has_standin_proxy(
        &self,
        space: slat_platform_api::legacy::SpaceId,
        window: LogicalWindowId,
    ) -> bool {
        self.0
            .layout_memory_for_space(space)
            .is_some_and(|memory| memory.has_standin_proxy(window))
    }

    fn cached_rebuild_rect(
        &self,
        space: slat_platform_api::legacy::SpaceId,
        window: LogicalWindowId,
    ) -> Option<Rect> {
        self.0
            .layout_memory_for_space(space)
            .and_then(|memory| memory.interaction_rect(window))
    }

    fn cached_rebuild_target(
        &self,
        space: slat_platform_api::legacy::SpaceId,
        window: LogicalWindowId,
    ) -> Option<slat_platform_api::legacy::SnapshotTarget> {
        self.0
            .layout_memory_for_space(space)
            .and_then(|memory| memory.projected_snapshot_target(window))
    }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    pub(in crate::engine_host) fn present_backdrop(&mut self) {
        let displays = match self.desktop.displays() {
            Ok(displays) => Some(displays),
            Err(error) => {
                self.report_error("active display unreadable", error.to_string());
                None
            }
        };
        self.derive_backdrop_presentation(Instant::now(), displays.as_deref(), true, true);
    }

    pub(crate) fn poll_session_window_set(&mut self) {
        if !self.desktop_io_enabled {
            return;
        }
        let Ok(windows) = self
            .desktop
            .windows(WindowFilterOptions::anywhere_any_window(), None)
        else {
            return;
        };
        let snapshot = windows
            .into_iter()
            .filter(|window| window.layer == WindowLayer::Normal)
            .map(|window| (window.id, window.is_on_screen))
            .collect::<BTreeSet<_>>();
        if self.session_poll.observe(snapshot) {
            if self.slot_drag.is_some() {
                self.cancel_slot_drag();
            }
            // An unobserved application's window set changed: the handle's
            // visible difference is derived from the WindowServer stack, so
            // the change re-computes it at the next tick (ADR-0043 §2). The
            // Split Divider's occluder list reads the same stack.
            self.mark_overlay_stack_dirty();
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::SessionWindowSetChanged);
        }
    }

    pub(in crate::engine_host) fn poll_session_window_set_if_due_at(&mut self, now: Instant) {
        // ADR-0011 fixes this fallback at one second. It is not the discovery
        // path for applications the daemon observes: their `AXWindowCreated`
        // attaches in the launch/activation batch. It only bounds how long an
        // unobserved or failed-to-observe application can go unnoticed.
        if self.session_poll.is_due(now) {
            self.session_poll.note_polled(now);
            self.poll_session_window_set();
        }
    }

    pub(in crate::engine_host) fn retain_managed_standins(&mut self) {
        let mut keep = self
            .spaces
            .tiling_window_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();
        // Preserve stand-ins for any still-managed window currently in flight
        // (including floating siblings pushing out/pulling back during
        // Maximize) and parked proxies releasing to floating.
        let managed: BTreeSet<_> = self.spaces.managed_window_ids().into_iter().collect();
        keep.extend(
            self.presentation
                .animated_windows()
                .into_iter()
                .filter(|window_id| managed.contains(window_id)),
        );
        keep.extend(self.presentation.release_proxy_windows());
        self.standins.retain_managed(&keep);
        // A window the reconcile no longer manages (application terminated or
        // hidden without a per-window fact) must not keep a timeline alive to
        // re-present a dismissed cover (ticket 06).
        self.cancel_transitions_not_kept(&keep);
        // A window the reconcile no longer manages is not written again by
        // slat, frame timeline included.
        self.retain_frame_animations_for_kept_windows(&keep);
    }

    /// Which stand-ins stand in for a window the user can see.
    fn visible_window_ids(
        &self,
        visible: &[(slat_platform_api::legacy::SpaceId, DisplayInfo)],
    ) -> BTreeSet<LogicalWindowId> {
        visible
            .iter()
            .flat_map(|(space, _)| {
                self.spaces
                    .view(*space)
                    // `window_ids` is chain + floating layer. Reading only the
                    // chain dropped a floating window's stand-in from the
                    // visible set, which unregistered its snapshot worker and
                    // left the cover without a screenshot (Item #170 P1).
                    .map(|view| view.window_ids())
                    .unwrap_or_default()
            })
            .collect()
    }

    pub(in crate::engine_host) fn sync_standin_visibility(
        &mut self,
        visible: &[(slat_platform_api::legacy::SpaceId, DisplayInfo)],
    ) {
        let visible_tiling = self.visible_window_ids(visible);
        self.standins.sync_visibility(&visible_tiling, false);
    }

    /// Re-order the presented stand-ins whose windows belong to a visible
    /// Space. macOS may hide `Transient` windows on a Space switch; ordering
    /// them in immediately avoids waiting for the snapshot gate and a fresh
    /// SCK `Ready`.
    pub(in crate::engine_host) fn order_in_visible_standins(&mut self) {
        let visible = match self.visible_spaces() {
            Ok(visible) => visible,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error);
                return;
            }
        };
        let visible_windows = self.visible_window_ids(&visible);
        self.standins.sync_visibility(&visible_windows, true);
    }

    pub(in crate::engine_host) fn sync_standin_visibility_from_current_displays(&mut self) {
        if let Ok(visible) = self.visible_spaces() {
            self.sync_standin_visibility(&visible);
        }
    }

    pub(in crate::engine_host) fn reconcile_standin_spaces(
        &mut self,
        visible: &[(slat_platform_api::legacy::SpaceId, DisplayInfo)],
    ) {
        let visible_spaces: BTreeSet<slat_platform_api::legacy::SpaceId> =
            visible.iter().map(|(space, _)| *space).collect();
        let animated = self.presentation.animated_windows();
        let facts = KnownSpacesFacts(&self.spaces);
        let outcome = self
            .standins
            .reconcile_spaces(&facts, &visible_spaces, &animated);
        for window_id in outcome.controls_to_refresh {
            self.present_standin_controls(window_id);
        }
        if outcome.rebuild_budget_exhausted {
            self.scheduler
                .mark_dirty(slat_engine::DirtyReason::StandinRebuildPending);
        }
    }

    pub(in crate::engine_host) fn forget_windows_from_other_spaces_and_dismiss(
        &mut self,
        window_ids: &[LogicalWindowId],
        keep: slat_platform_api::legacy::SpaceId,
    ) -> bool {
        for window_id in window_ids {
            if self
                .spaces
                .window_space(*window_id)
                .is_some_and(|space| space != keep)
            {
                // Forgotten from its other Space (ADR-0024).
                self.standins.retire_for_other_space(*window_id, keep);
                // Forgotten from its other Space: no frame timeline may write
                // it there.
                if let Some(surface) = self.active_surface(*window_id) {
                    self.forget_frame_animation(surface);
                }
            }
        }
        self.spaces.forget_windows_in_other_spaces(window_ids, keep)
    }
}
