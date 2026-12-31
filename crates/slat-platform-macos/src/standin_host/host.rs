//! Concrete `StandInHost` module: owns stand-in lifecycle, screenshot cache,
//! surface identity bindings, parking suppressions, and Stand-In Space Reconcile.

use super::controls::StandInControlsState;
use super::parking_lease::{ParkingLeases, ParkingSuppressionOwner, SuppressionHandle};
use super::runtime::SnapshotRuntime;
use super::snapshot_coordinator::SnapshotCoordinator;
use super::space::StandInSpaceReconciler;
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading,
    LogicalWindowId, Point, ProxyInventory, Rect, SnapshotTarget, StandIn, StandInContent,
    StandInPresenter, WindowId, WindowReading, WindowWriting,
};
use slat_platform_api::{PresentedStandIn, StandInTeardown};
use std::collections::{BTreeMap, BTreeSet};

/// Convert the platform presenter's `LogicalWindowId` encoding of a platform
/// window number back to the surface handle the engine uses.
pub fn platform_window_number(number: LogicalWindowId) -> Option<WindowId> {
    u32::try_from(number.0).ok().map(WindowId)
}

/// Outer-seam ports injected into [`StandInHost`].
pub struct StandInHostPorts {
    pub presenter: Box<dyn StandInPresenter>,
    pub snapshots: Box<dyn SnapshotRuntime>,
    pub writer: Box<dyn WindowWriting>,
    /// Live window facts for landing verification (`settle_landing`).
    pub window_reading: Box<dyn WindowReading>,
    /// Display and Space facts for landing verification and Stand-In Space Reconcile.
    pub display_reading: Box<dyn DisplayAndSpaceReading>,
    /// The `standin-space` diagnostic sink owned exclusively by `StandInHost`.
    pub diagnostics: Box<dyn DiagnosticsReporting>,
}

pub struct StandInHost {
    pub(super) presenter: Box<dyn StandInPresenter>,
    pub(super) snapshots: SnapshotCoordinator,
    pub(super) writer: Box<dyn WindowWriting>,
    pub(super) window_reading: Box<dyn WindowReading>,
    pub(super) display_reading: Box<dyn DisplayAndSpaceReading>,
    pub(super) diagnostics: Box<dyn DiagnosticsReporting>,
    pub(super) presented_rects: BTreeMap<LogicalWindowId, Rect>,
    pub(super) surface_by_logical: BTreeMap<LogicalWindowId, WindowId>,
    pub(super) logical_by_surface: BTreeMap<WindowId, LogicalWindowId>,
    pub(super) parking_leases: ParkingLeases,
    pub(super) standin_fade_out_duration_ms: u32,
    pub(super) space_reconciler: StandInSpaceReconciler,
    pub(super) default_test_ports: bool,
    pub(super) controls: StandInControlsState,
}

impl StandInHost {
    pub fn new(ports: StandInHostPorts, standin_fade_out_duration_ms: u32) -> Self {
        Self {
            presenter: ports.presenter,
            snapshots: SnapshotCoordinator::new(ports.snapshots),
            writer: ports.writer,
            window_reading: ports.window_reading,
            display_reading: ports.display_reading,
            diagnostics: ports.diagnostics,
            presented_rects: BTreeMap::new(),
            surface_by_logical: BTreeMap::new(),
            logical_by_surface: BTreeMap::new(),
            parking_leases: ParkingLeases::default(),
            standin_fade_out_duration_ms,
            space_reconciler: StandInSpaceReconciler::default(),
            default_test_ports: false,
            controls: StandInControlsState::new(
                crate::presentation_specs::StandInControlsPresentationSpec::default(),
            ),
        }
    }

    pub fn bind_presentation_suppression(&mut self, suppression: SuppressionHandle) {
        self.parking_leases.bind_suppression(suppression);
    }

    /// Bind any live suppression predicate (the daemon's Control Action Grace
    /// handle in tests) as the presentation suppression source.
    pub fn bind_control_grace<T>(&mut self, grace: T)
    where
        T: slat_platform_api::StandInPresentationSuppression + 'static,
    {
        self.parking_leases
            .bind_suppression(std::rc::Rc::new(grace));
    }

    pub fn start(&mut self) {
        self.snapshots.start();
    }

    pub fn advance(&mut self, now: std::time::Instant) {
        self.presenter.advance(now);
    }

    pub fn refresh_snapshots_if_due(&mut self, now: std::time::Instant) {
        self.snapshots.refresh_if_due(now);
    }

    pub fn snapshot_next_deadline(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        self.snapshots.next_deadline(now)
    }

    pub fn stop(&mut self) {
        self.snapshots.stop();
        self.presented_rects.clear();
        self.parking_leases.clear_push_owners();
        self.space_reconciler.clear();
    }

    pub fn teardown(&mut self, scope: StandInTeardown) {
        match scope {
            StandInTeardown::DismissAll => {
                self.dismiss_all_inner();
                self.space_reconciler.clear();
            }
            StandInTeardown::DismissExcept(keep) => {
                let ids = self
                    .presented_rects
                    .keys()
                    .copied()
                    .filter(|id| !keep.contains(id))
                    .collect::<Vec<_>>();
                for logical in ids {
                    self.dismiss(logical);
                }
                self.space_reconciler.clear();
            }
            StandInTeardown::RetireAll => {
                self.dismiss_all_inner();
                self.snapshots.clear_cache_and_diagnostics();
                self.space_reconciler.clear();
                self.presenter.retire_all();
            }
        }
    }

    fn dismiss_all_inner(&mut self) {
        let ids = self.presented_rects.keys().copied().collect::<Vec<_>>();
        for logical in ids {
            self.dismiss(logical);
        }
        self.snapshots.clear_active();
        self.parking_leases.clear_push_owners();
    }

    pub fn retain_managed(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        let managed = self
            .presented_rects
            .keys()
            .copied()
            .chain(self.snapshots.tracked_windows())
            .collect::<BTreeSet<_>>();
        for logical in managed {
            if !keep.contains(&logical) {
                let was_presented = self.presented_rects.contains_key(&logical);
                let window = self.window_label(logical);
                self.retire(logical);
                self.snapshots.forget_screenshot(logical);
                self.space_reconciler.pending.remove(&logical);
                if was_presented {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window);
                    fields.insert("reason".into(), "window left management".into());
                    self.diagnostics.report(DiagnosticEvent::new(
                        DiagnosticLevel::Notice,
                        "stand-in retired; window left management",
                        fields,
                        BTreeMap::new(),
                    ));
                }
            }
        }
    }

    pub fn bind_identity(&mut self, logical: LogicalWindowId, surface: WindowId) {
        if let Some(previous) = self.surface_by_logical.insert(logical, surface)
            && previous != surface
        {
            self.logical_by_surface.remove(&previous);
        }
        self.logical_by_surface.insert(surface, logical);
    }

    pub fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.bind_identity(logical, new_surface);
    }

    pub fn unbind_identity(&mut self, logical: LogicalWindowId) {
        if let Some(surface) = self.surface_by_logical.remove(&logical) {
            self.logical_by_surface.remove(&surface);
        }
    }

    pub fn sync_visibility(&mut self, visible: &BTreeSet<LogicalWindowId>, order_in: bool) {
        let surface_by_logical = &self.surface_by_logical;
        self.snapshots.sync_visibility(visible, |logical| {
            Self::lookup_surface(surface_by_logical, logical)
        });
        if order_in {
            let targets = self
                .presented_rects
                .keys()
                .copied()
                .filter(|logical| visible.contains(logical))
                .collect::<Vec<_>>();
            for logical in targets {
                self.order_in_standin(logical);
            }
        }
    }

    pub fn set_parking_suppressed(
        &mut self,
        owner: ParkingSuppressionOwner,
        windows: &BTreeSet<LogicalWindowId>,
    ) {
        self.parking_leases.set(owner, windows);
    }

    pub fn follow_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        if !self.presented_rects.contains_key(&stand_in) {
            return self.set_stand_in_frame(stand_in, rect);
        }
        let moved = self.presenter.set_stand_in_frame(stand_in, rect);
        if moved {
            self.presented_rects.insert(stand_in, rect);
        }
        moved
    }

    pub fn hit_test(&self, point: Point) -> Option<LogicalWindowId> {
        self.presented_rects
            .iter()
            .find_map(|(logical, rect)| rect.contains(point).then_some(*logical))
    }

    pub fn presented(&self, logical: LogicalWindowId) -> Option<PresentedStandIn> {
        let rect = self.presented_rects.get(&logical).copied()?;
        Some(PresentedStandIn {
            logical,
            rect,
            platform_window: self
                .presenter
                .stand_in_window_number(logical)
                .and_then(platform_window_number),
            snapshot_target: self.snapshots.target_for(logical),
        })
    }

    pub fn presented_all(&self) -> impl Iterator<Item = PresentedStandIn> + '_ {
        self.presented_rects
            .iter()
            .map(|(&logical, &rect)| PresentedStandIn {
                logical,
                rect,
                platform_window: self
                    .presenter
                    .stand_in_window_number(logical)
                    .and_then(platform_window_number),
                snapshot_target: self.snapshots.target_for(logical),
            })
    }

    #[allow(dead_code)]
    pub fn proxy_inventory(&self) -> ProxyInventory {
        self.presenter.proxy_inventory()
    }

    fn lookup_surface(
        surface_by_logical: &BTreeMap<LogicalWindowId, WindowId>,
        logical: LogicalWindowId,
    ) -> Option<WindowId> {
        if let Some(surface) = surface_by_logical.get(&logical).copied() {
            return Some(surface);
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            u32::try_from(logical.0).ok().map(WindowId)
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            None
        }
    }

    pub fn surface_for(&self, logical: LogicalWindowId) -> Option<WindowId> {
        Self::lookup_surface(&self.surface_by_logical, logical)
    }

    pub fn lookup_logical(
        logical_by_surface: &BTreeMap<WindowId, LogicalWindowId>,
        surface: WindowId,
    ) -> Option<LogicalWindowId> {
        if let Some(logical) = logical_by_surface.get(&surface).copied() {
            return Some(logical);
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            Some(LogicalWindowId(u64::from(surface.0)))
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            None
        }
    }

    pub fn window_label(&self, logical: LogicalWindowId) -> String {
        self.surface_for(logical)
            .map(|surface| surface.0.to_string())
            .unwrap_or_else(|| logical.0.to_string())
    }

    pub fn standin_content_to_keep(&self, logical: LogicalWindowId) -> StandInContent {
        StandInContent::Snapshot(self.snapshots.cached_screenshot(logical).cloned())
    }

    pub fn forget_presentation(&mut self, stand_in: StandIn) -> bool {
        let surface = self.surface_for(stand_in);
        self.snapshots.forget_presentation(stand_in, surface);
        self.presented_rects.remove(&stand_in).is_some()
    }

    pub fn register_deferred_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        if self.surface_for(stand_in).is_none() {
            return;
        }
        self.snapshots.register_deferred(stand_in, target);
    }
}
