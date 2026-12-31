//! Semantic stand-in host port driven by the daemon's engine host.
//!
//! The trait is the single seam between the engine orchestration and the
//! stand-in host (currently daemon-owned, later the implementation package).
//! Every method speaks semantic values, never AppKit or implementation types.

use crate::standin::{
    PresentedStandIn, ProxyInventory, SnapshotTarget, StandIn, StandInContent,
    StandInControlsPresentation, StandInLanding, StandInMode, StandInWrite,
};
use slat_core::{LogicalWindowId, Point, Rect, SpaceId, WindowId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

/// Which owner currently holds a parking-suppression hold on a stand-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParkingSuppressionOwner {
    Transition,
    SplitHandleFollow,
    SlotDragFollow,
}

/// Explicit teardown scope for pause, tiling-off, and shutdown transitions.
#[derive(Debug, Default)]
pub enum StandInTeardown {
    /// Hide all covers, preserve resident proxies and screenshot cache, and
    /// clear pending Space rebuilds and parking suppressions.
    #[default]
    DismissAll,
    /// Hide covers except `keep` (e.g., proxy-release fades on tiling-off) and
    /// clear pending Space rebuilds.
    DismissExcept(BTreeSet<LogicalWindowId>),
    /// Hide and destroy all resident platform proxy windows, drop screenshot
    /// caches, and clear pending Space rebuilds (daemon shutdown).
    RetireAll,
}

/// Shared zero-flash background presentation outcome map, keyed by surface.
pub type BackgroundPresentationGate = Rc<RefCell<BTreeMap<WindowId, bool>>>;

/// Outcome of attempting to relocate a stand-in when its real window changed
/// Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInSpaceRelocation {
    NotPresented,
    Moved,
    Retired,
}

/// Structured side-effects returned after Stand-In Space Reconcile.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[must_use]
pub struct SpaceReconcileOutcome {
    /// Windows whose stand-in was rewritten or rebuilt and need their control
    /// cluster re-pushed by the engine host.
    pub controls_to_refresh: Vec<LogicalWindowId>,
    /// Per-reconcile rebuild budget was exhausted; the caller must mark the
    /// rebuild pending.
    pub rebuild_budget_exhausted: bool,
}

/// Read-only layout state Stand-In Space Reconcile reads for one window.
///
/// The daemon adapts its layout memory to this semantic view; the port never
/// names domain types.
pub trait StandInSpaceFacts {
    fn tiling_windows(&self) -> Vec<LogicalWindowId>;
    fn window_space(&self, window: LogicalWindowId) -> Option<SpaceId>;
    fn has_standin_proxy(&self, space: SpaceId, window: LogicalWindowId) -> bool;
    fn cached_rebuild_rect(&self, space: SpaceId, window: LogicalWindowId) -> Option<Rect>;
    fn cached_rebuild_target(
        &self,
        space: SpaceId,
        window: LogicalWindowId,
    ) -> Option<SnapshotTarget>;
}

/// Live answer to "is this window's stand-in presentation suppressed right
/// now" (the shared control-action grace fact).
pub trait StandInPresentationSuppression {
    fn suppresses(&self, window: LogicalWindowId) -> bool;
}

/// The complete semantic seam the engine host uses to drive stand-in
/// presentation, parking, snapshot/rebuild state, and controls.
pub trait StandInHostPort {
    // --- presentation lifecycle ---

    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent);

    /// Move an already-shown stand-in window to `target_space` directly.
    fn move_to_space(&mut self, _stand_in: StandIn, _target_space: SpaceId) -> bool {
        false
    }

    /// Present a stand-in directly on a non-active `target_space` without
    /// flashing the active Space.
    fn present_on_space(
        &mut self,
        _stand_in: StandIn,
        _target_space: SpaceId,
        _rect: Rect,
        _mode: StandInMode,
        _content: StandInContent,
    ) -> bool {
        false
    }

    fn set_mode(&mut self, _stand_in: StandIn, _mode: StandInMode) {}

    fn dismiss(&mut self, stand_in: StandIn);

    fn order_in_standin(&mut self, _stand_in: StandIn) {}

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        let _ = duration_ms;
        self.dismiss(stand_in);
    }

    fn retire(&mut self, stand_in: StandIn) {
        self.dismiss(stand_in);
    }

    fn reveal_real(&mut self, _stand_in: StandIn) {}

    fn retire_all(&mut self) {}

    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        if landing == StandInLanding::Hide {
            self.dismiss(stand_in);
        }
    }

    fn settle_landing(
        &mut self,
        _logical: LogicalWindowId,
        _write: StandInWrite,
        _target_override: Option<Rect>,
    ) -> StandInLanding {
        StandInLanding::Hide
    }

    fn teardown(&mut self, _scope: StandInTeardown) {}

    fn start(&mut self) {}

    fn stop(&mut self) {}

    fn advance(&mut self, _now: Instant) {}

    fn retain_managed(&mut self, _keep: &BTreeSet<LogicalWindowId>) {}

    // --- inspection & hit testing ---

    fn hit_test(&self, _point: Point) -> Option<LogicalWindowId> {
        None
    }

    fn presented(&self, _logical: LogicalWindowId) -> Option<PresentedStandIn> {
        None
    }

    fn presented_all(&self) -> Box<dyn Iterator<Item = PresentedStandIn> + '_> {
        Box::new(std::iter::empty())
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        ProxyInventory::default()
    }

    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<LogicalWindowId> {
        None
    }

    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        None
    }

    // --- surface identity ---

    fn bind_identity(&mut self, _logical: LogicalWindowId, _surface: WindowId) {}

    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.bind_identity(logical, new_surface);
    }

    fn unbind_identity(&mut self, _logical: LogicalWindowId) {}

    // --- parking & suppression ---

    fn set_parking_suppressed(
        &mut self,
        _owner: ParkingSuppressionOwner,
        _windows: &BTreeSet<LogicalWindowId>,
    ) {
    }

    fn bind_presentation_suppression(
        &mut self,
        _suppression: Rc<dyn StandInPresentationSuppression>,
    ) {
    }

    // --- snapshot & rebuild state ---

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}

    fn drain_events(&mut self) {}

    fn refresh_snapshots_if_due(&mut self, _now: Instant) {}

    fn snapshot_next_deadline(&self, _now: Instant) -> Option<Instant> {
        None
    }

    fn sync_visibility(&mut self, _visible: &BTreeSet<LogicalWindowId>, _order_in: bool) {}

    fn reconcile_spaces(
        &mut self,
        _spaces: &dyn StandInSpaceFacts,
        _visible_spaces: &BTreeSet<SpaceId>,
        _animated: &BTreeSet<LogicalWindowId>,
    ) -> SpaceReconcileOutcome {
        SpaceReconcileOutcome::default()
    }

    fn relocate_for_space_change(
        &mut self,
        _window_id: LogicalWindowId,
        _from_space: Option<SpaceId>,
        _to_space: SpaceId,
        _reason: &str,
        _queue_rebuild_if_hidden: bool,
        _retire_with_notice: bool,
    ) -> StandInSpaceRelocation {
        StandInSpaceRelocation::NotPresented
    }

    fn retire_for_other_space(&mut self, window_id: LogicalWindowId, _keep_space: SpaceId) {
        self.retire(window_id);
    }

    fn with_background_space(
        &mut self,
        _target_space: SpaceId,
        _existing_proxies: &BTreeSet<LogicalWindowId>,
        _gate: BackgroundPresentationGate,
        _run: &mut dyn FnMut(&mut dyn StandInHostPort),
    ) {
    }

    // --- controls ---

    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {}

    fn present_controls(&mut self, _stand_in: StandIn, _controls: StandInControlsPresentation) {}

    // --- frame timeline & geometry follow ---

    fn follow_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        self.set_stand_in_frame(stand_in, rect)
    }

    fn begin_stand_in_frame_timeline(&mut self, _stand_in: StandIn, _target: Rect) {}

    fn set_stand_in_frame(&mut self, _stand_in: StandIn, _rect: Rect) -> bool {
        true
    }

    fn begin_stand_in_flight(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }

    fn end_stand_in_frame_timeline(&mut self, _stand_in: StandIn) {}

    fn set_stand_in_opacity(&mut self, _stand_in: StandIn, _alpha: f64) {}
}

#[cfg(test)]
mod tests {
    use super::StandInHostPort;
    use crate::standin::{StandIn, StandInContent, StandInLanding};
    use slat_core::{LogicalWindowId, Rect};

    #[derive(Default)]
    struct RecordingPort {
        events: Vec<String>,
    }

    impl StandInHostPort for RecordingPort {
        fn present(&mut self, stand_in: StandIn, _rect: Rect, _content: StandInContent) {
            self.events.push(format!("present:{}", stand_in.0));
        }

        fn dismiss(&mut self, stand_in: StandIn) {
            self.events.push(format!("dismiss:{}", stand_in.0));
        }
    }

    #[test]
    fn default_settle_hides_only_for_hide_landing() {
        let mut port = RecordingPort::default();
        port.settle(LogicalWindowId(1), StandInLanding::KeepShown);
        assert!(port.events.is_empty());
        port.settle(LogicalWindowId(1), StandInLanding::Hide);
        assert_eq!(port.events, ["dismiss:1"]);
    }

    #[test]
    fn stand_in_host_port_is_object_safe_and_boxable() {
        let mut port: Box<dyn StandInHostPort> = Box::new(RecordingPort::default());
        port.present(
            LogicalWindowId(2),
            Rect::new(0.0, 0.0, 10.0, 10.0),
            StandInContent::Snapshot(None),
        );
        port.dismiss_with_fade(LogicalWindowId(2), 120);
        assert_eq!(
            port.presented_all().count(),
            0,
            "a port without presented stand-ins reports none"
        );
    }
}

impl<T: StandInHostPort + ?Sized> StandInHostPort for Box<T> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        (**self).present(stand_in, rect, content);
    }
    fn move_to_space(&mut self, _stand_in: StandIn, _target_space: SpaceId) -> bool {
        (**self).move_to_space(_stand_in, _target_space)
    }
    fn present_on_space(
        &mut self,
        _stand_in: StandIn,
        _target_space: SpaceId,
        _rect: Rect,
        _mode: StandInMode,
        _content: StandInContent,
    ) -> bool {
        (**self).present_on_space(_stand_in, _target_space, _rect, _mode, _content)
    }
    fn set_mode(&mut self, _stand_in: StandIn, _mode: StandInMode) {
        (**self).set_mode(_stand_in, _mode);
    }
    fn dismiss(&mut self, stand_in: StandIn) {
        (**self).dismiss(stand_in);
    }
    fn order_in_standin(&mut self, _stand_in: StandIn) {
        (**self).order_in_standin(_stand_in);
    }
    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        (**self).dismiss_with_fade(stand_in, duration_ms);
    }
    fn retire(&mut self, stand_in: StandIn) {
        (**self).retire(stand_in);
    }
    fn reveal_real(&mut self, _stand_in: StandIn) {
        (**self).reveal_real(_stand_in);
    }
    fn retire_all(&mut self) {
        (**self).retire_all();
    }
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        (**self).settle(stand_in, landing);
    }
    fn settle_landing(
        &mut self,
        _logical: LogicalWindowId,
        _write: StandInWrite,
        _target_override: Option<Rect>,
    ) -> StandInLanding {
        (**self).settle_landing(_logical, _write, _target_override)
    }
    fn teardown(&mut self, _scope: StandInTeardown) {
        (**self).teardown(_scope);
    }
    fn start(&mut self) {
        (**self).start();
    }
    fn stop(&mut self) {
        (**self).stop();
    }
    fn advance(&mut self, _now: Instant) {
        (**self).advance(_now);
    }
    fn retain_managed(&mut self, _keep: &BTreeSet<LogicalWindowId>) {
        (**self).retain_managed(_keep);
    }
    fn hit_test(&self, _point: Point) -> Option<LogicalWindowId> {
        (**self).hit_test(_point)
    }
    fn presented(&self, _logical: LogicalWindowId) -> Option<PresentedStandIn> {
        (**self).presented(_logical)
    }
    fn presented_all(&self) -> Box<dyn Iterator<Item = PresentedStandIn> + '_> {
        (**self).presented_all()
    }
    fn proxy_inventory(&self) -> ProxyInventory {
        (**self).proxy_inventory()
    }
    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<LogicalWindowId> {
        (**self).stand_in_window_number(_stand_in)
    }
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        (**self).stand_in_window_frame(_stand_in)
    }
    fn bind_identity(&mut self, _logical: LogicalWindowId, _surface: WindowId) {
        (**self).bind_identity(_logical, _surface);
    }
    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        (**self).rebind_surface(logical, new_surface);
    }
    fn unbind_identity(&mut self, _logical: LogicalWindowId) {
        (**self).unbind_identity(_logical);
    }
    fn set_parking_suppressed(
        &mut self,
        _owner: ParkingSuppressionOwner,
        _windows: &BTreeSet<LogicalWindowId>,
    ) {
        (**self).set_parking_suppressed(_owner, _windows);
    }
    fn bind_presentation_suppression(
        &mut self,
        _suppression: Rc<dyn StandInPresentationSuppression>,
    ) {
        (**self).bind_presentation_suppression(_suppression);
    }
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {
        (**self).register_snapshot(_stand_in, _target);
    }
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {
        (**self).unregister_snapshot(_stand_in);
    }
    fn drain_events(&mut self) {
        (**self).drain_events();
    }
    fn refresh_snapshots_if_due(&mut self, _now: Instant) {
        (**self).refresh_snapshots_if_due(_now);
    }
    fn snapshot_next_deadline(&self, _now: Instant) -> Option<Instant> {
        (**self).snapshot_next_deadline(_now)
    }
    fn sync_visibility(&mut self, _visible: &BTreeSet<LogicalWindowId>, _order_in: bool) {
        (**self).sync_visibility(_visible, _order_in);
    }
    fn reconcile_spaces(
        &mut self,
        _spaces: &dyn StandInSpaceFacts,
        _visible_spaces: &BTreeSet<SpaceId>,
        _animated: &BTreeSet<LogicalWindowId>,
    ) -> SpaceReconcileOutcome {
        (**self).reconcile_spaces(_spaces, _visible_spaces, _animated)
    }
    fn relocate_for_space_change(
        &mut self,
        _window_id: LogicalWindowId,
        _from_space: Option<SpaceId>,
        _to_space: SpaceId,
        _reason: &str,
        _queue_rebuild_if_hidden: bool,
        _retire_with_notice: bool,
    ) -> StandInSpaceRelocation {
        (**self).relocate_for_space_change(
            _window_id,
            _from_space,
            _to_space,
            _reason,
            _queue_rebuild_if_hidden,
            _retire_with_notice,
        )
    }
    fn retire_for_other_space(&mut self, window_id: LogicalWindowId, _keep_space: SpaceId) {
        (**self).retire_for_other_space(window_id, _keep_space);
    }
    fn with_background_space(
        &mut self,
        _target_space: SpaceId,
        _existing_proxies: &BTreeSet<LogicalWindowId>,
        _gate: BackgroundPresentationGate,
        _run: &mut dyn FnMut(&mut dyn StandInHostPort),
    ) {
        (**self).with_background_space(_target_space, _existing_proxies, _gate, _run);
    }
    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {
        (**self).set_controls_visible(_stand_in, _visible);
    }
    fn present_controls(&mut self, _stand_in: StandIn, _controls: StandInControlsPresentation) {
        (**self).present_controls(_stand_in, _controls);
    }
    fn follow_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        (**self).follow_frame(stand_in, rect)
    }
    fn begin_stand_in_frame_timeline(&mut self, _stand_in: StandIn, _target: Rect) {
        (**self).begin_stand_in_frame_timeline(_stand_in, _target);
    }
    fn set_stand_in_frame(&mut self, _stand_in: StandIn, _rect: Rect) -> bool {
        (**self).set_stand_in_frame(_stand_in, _rect)
    }
    fn begin_stand_in_flight(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        (**self).begin_stand_in_flight(_stand_in, _target, _duration_ms)
    }
    fn end_stand_in_frame_timeline(&mut self, _stand_in: StandIn) {
        (**self).end_stand_in_frame_timeline(_stand_in);
    }
    fn set_stand_in_opacity(&mut self, _stand_in: StandIn, _alpha: f64) {
        (**self).set_stand_in_opacity(_stand_in, _alpha);
    }
}

impl<T: StandInHostPort + ?Sized> StandInHostPort for std::rc::Rc<std::cell::RefCell<T>> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.borrow_mut().present(stand_in, rect, content);
    }
    fn move_to_space(&mut self, _stand_in: StandIn, _target_space: SpaceId) -> bool {
        self.borrow_mut().move_to_space(_stand_in, _target_space)
    }
    fn present_on_space(
        &mut self,
        _stand_in: StandIn,
        _target_space: SpaceId,
        _rect: Rect,
        _mode: StandInMode,
        _content: StandInContent,
    ) -> bool {
        self.borrow_mut()
            .present_on_space(_stand_in, _target_space, _rect, _mode, _content)
    }
    fn set_mode(&mut self, _stand_in: StandIn, _mode: StandInMode) {
        self.borrow_mut().set_mode(_stand_in, _mode);
    }
    fn dismiss(&mut self, stand_in: StandIn) {
        self.borrow_mut().dismiss(stand_in);
    }
    fn order_in_standin(&mut self, _stand_in: StandIn) {
        self.borrow_mut().order_in_standin(_stand_in);
    }
    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.borrow_mut().dismiss_with_fade(stand_in, duration_ms);
    }
    fn retire(&mut self, stand_in: StandIn) {
        self.borrow_mut().retire(stand_in);
    }
    fn reveal_real(&mut self, _stand_in: StandIn) {
        self.borrow_mut().reveal_real(_stand_in);
    }
    fn retire_all(&mut self) {
        self.borrow_mut().retire_all();
    }
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        self.borrow_mut().settle(stand_in, landing);
    }
    fn settle_landing(
        &mut self,
        _logical: LogicalWindowId,
        _write: StandInWrite,
        _target_override: Option<Rect>,
    ) -> StandInLanding {
        self.borrow_mut()
            .settle_landing(_logical, _write, _target_override)
    }
    fn teardown(&mut self, _scope: StandInTeardown) {
        self.borrow_mut().teardown(_scope);
    }
    fn start(&mut self) {
        self.borrow_mut().start();
    }
    fn stop(&mut self) {
        self.borrow_mut().stop();
    }
    fn advance(&mut self, _now: Instant) {
        self.borrow_mut().advance(_now);
    }
    fn retain_managed(&mut self, _keep: &BTreeSet<LogicalWindowId>) {
        self.borrow_mut().retain_managed(_keep);
    }
    fn hit_test(&self, _point: Point) -> Option<LogicalWindowId> {
        self.borrow_mut().hit_test(_point)
    }
    fn presented(&self, _logical: LogicalWindowId) -> Option<PresentedStandIn> {
        self.borrow_mut().presented(_logical)
    }
    fn presented_all(&self) -> Box<dyn Iterator<Item = PresentedStandIn> + '_> {
        let items: Vec<PresentedStandIn> = self.borrow_mut().presented_all().collect();
        Box::new(items.into_iter())
    }
    fn proxy_inventory(&self) -> ProxyInventory {
        self.borrow_mut().proxy_inventory()
    }
    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<LogicalWindowId> {
        self.borrow_mut().stand_in_window_number(_stand_in)
    }
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        self.borrow_mut().stand_in_window_frame(_stand_in)
    }
    fn bind_identity(&mut self, _logical: LogicalWindowId, _surface: WindowId) {
        self.borrow_mut().bind_identity(_logical, _surface);
    }
    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        self.borrow_mut().rebind_surface(logical, new_surface);
    }
    fn unbind_identity(&mut self, _logical: LogicalWindowId) {
        self.borrow_mut().unbind_identity(_logical);
    }
    fn set_parking_suppressed(
        &mut self,
        _owner: ParkingSuppressionOwner,
        _windows: &BTreeSet<LogicalWindowId>,
    ) {
        self.borrow_mut().set_parking_suppressed(_owner, _windows);
    }
    fn bind_presentation_suppression(
        &mut self,
        _suppression: Rc<dyn StandInPresentationSuppression>,
    ) {
        self.borrow_mut()
            .bind_presentation_suppression(_suppression);
    }
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {
        self.borrow_mut().register_snapshot(_stand_in, _target);
    }
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {
        self.borrow_mut().unregister_snapshot(_stand_in);
    }
    fn drain_events(&mut self) {
        self.borrow_mut().drain_events();
    }
    fn refresh_snapshots_if_due(&mut self, _now: Instant) {
        self.borrow_mut().refresh_snapshots_if_due(_now);
    }
    fn snapshot_next_deadline(&self, _now: Instant) -> Option<Instant> {
        self.borrow_mut().snapshot_next_deadline(_now)
    }
    fn sync_visibility(&mut self, _visible: &BTreeSet<LogicalWindowId>, _order_in: bool) {
        self.borrow_mut().sync_visibility(_visible, _order_in);
    }
    fn reconcile_spaces(
        &mut self,
        _spaces: &dyn StandInSpaceFacts,
        _visible_spaces: &BTreeSet<SpaceId>,
        _animated: &BTreeSet<LogicalWindowId>,
    ) -> SpaceReconcileOutcome {
        self.borrow_mut()
            .reconcile_spaces(_spaces, _visible_spaces, _animated)
    }
    fn relocate_for_space_change(
        &mut self,
        _window_id: LogicalWindowId,
        _from_space: Option<SpaceId>,
        _to_space: SpaceId,
        _reason: &str,
        _queue_rebuild_if_hidden: bool,
        _retire_with_notice: bool,
    ) -> StandInSpaceRelocation {
        self.borrow_mut().relocate_for_space_change(
            _window_id,
            _from_space,
            _to_space,
            _reason,
            _queue_rebuild_if_hidden,
            _retire_with_notice,
        )
    }
    fn retire_for_other_space(&mut self, window_id: LogicalWindowId, _keep_space: SpaceId) {
        self.borrow_mut()
            .retire_for_other_space(window_id, _keep_space);
    }
    fn with_background_space(
        &mut self,
        _target_space: SpaceId,
        _existing_proxies: &BTreeSet<LogicalWindowId>,
        _gate: BackgroundPresentationGate,
        _run: &mut dyn FnMut(&mut dyn StandInHostPort),
    ) {
        self.borrow_mut()
            .with_background_space(_target_space, _existing_proxies, _gate, _run);
    }
    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {
        self.borrow_mut().set_controls_visible(_stand_in, _visible);
    }
    fn present_controls(&mut self, _stand_in: StandIn, _controls: StandInControlsPresentation) {
        self.borrow_mut().present_controls(_stand_in, _controls);
    }
    fn follow_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        self.borrow_mut().follow_frame(stand_in, rect)
    }
    fn begin_stand_in_frame_timeline(&mut self, _stand_in: StandIn, _target: Rect) {
        self.borrow_mut()
            .begin_stand_in_frame_timeline(_stand_in, _target);
    }
    fn set_stand_in_frame(&mut self, _stand_in: StandIn, _rect: Rect) -> bool {
        self.borrow_mut().set_stand_in_frame(_stand_in, _rect)
    }
    fn begin_stand_in_flight(
        &mut self,
        _stand_in: StandIn,
        _target: Rect,
        _duration_ms: u64,
    ) -> bool {
        self.borrow_mut()
            .begin_stand_in_flight(_stand_in, _target, _duration_ms)
    }
    fn end_stand_in_frame_timeline(&mut self, _stand_in: StandIn) {
        self.borrow_mut().end_stand_in_frame_timeline(_stand_in);
    }
    fn set_stand_in_opacity(&mut self, _stand_in: StandIn, _alpha: f64) {
        self.borrow_mut().set_stand_in_opacity(_stand_in, _alpha);
    }
}
