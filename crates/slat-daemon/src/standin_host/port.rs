//! `StandInHostPort` implementation for the daemon stand-in host, plus the
//! two thin directional bridges between the semantic port and the domain's
//! `StandInPresenter` layout seam.

use super::host::StandInHost;
use slat_core::{LogicalWindowId, Point, Rect, SpaceId, WindowId};
use slat_domain::{StandIn, StandInContent, StandInMode, StandInPresenter};
use slat_platform_api::{
    BackgroundPresentationGate, ParkingSuppressionOwner, PresentedStandIn, ProxyInventory,
    SnapshotTarget, SpaceReconcileOutcome, StandInControlsPresentation, StandInHostPort,
    StandInLanding, StandInPresentationSuppression, StandInSpaceFacts, StandInSpaceRelocation,
    StandInTeardown, StandInWrite,
};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

impl StandInHostPort for StandInHost {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        StandInPresenter::present(self, stand_in, rect, content);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        StandInPresenter::move_to_space(self, stand_in, target_space)
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        StandInPresenter::present_on_space(self, stand_in, target_space, rect, mode, content)
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        StandInPresenter::set_mode(self, stand_in, mode);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        StandInPresenter::dismiss(self, stand_in);
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        StandInPresenter::order_in_standin(self, stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        StandInPresenter::dismiss_with_fade(self, stand_in, duration_ms);
    }

    fn retire(&mut self, stand_in: StandIn) {
        StandInPresenter::retire(self, stand_in);
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        StandInPresenter::reveal_real(self, stand_in);
    }

    fn retire_all(&mut self) {
        StandInPresenter::retire_all(self);
    }

    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        StandInPresenter::settle(self, stand_in, landing);
    }

    fn settle_landing(
        &mut self,
        logical: LogicalWindowId,
        write: StandInWrite,
        target_override: Option<Rect>,
    ) -> StandInLanding {
        StandInHost::settle_landing(self, logical, write, target_override)
    }

    fn teardown(&mut self, scope: StandInTeardown) {
        StandInHost::teardown(self, scope);
    }

    fn start(&mut self) {
        StandInHost::start(self);
    }

    fn stop(&mut self) {
        StandInHost::stop(self);
    }

    fn advance(&mut self, now: Instant) {
        StandInHost::advance(self, now);
    }

    fn retain_managed(&mut self, keep: &BTreeSet<LogicalWindowId>) {
        StandInHost::retain_managed(self, keep);
    }

    fn hit_test(&self, point: Point) -> Option<LogicalWindowId> {
        StandInHost::hit_test(self, point)
    }

    fn presented(&self, logical: LogicalWindowId) -> Option<PresentedStandIn> {
        StandInHost::presented(self, logical)
    }

    fn presented_all(&self) -> Box<dyn Iterator<Item = PresentedStandIn> + '_> {
        Box::new(StandInHost::presented_all(self))
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        StandInHost::proxy_inventory(self)
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        StandInPresenter::stand_in_window_number(self, stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        StandInPresenter::stand_in_window_frame(self, stand_in)
    }

    fn bind_identity(&mut self, logical: LogicalWindowId, surface: WindowId) {
        StandInHost::bind_identity(self, logical, surface);
    }

    fn rebind_surface(&mut self, logical: LogicalWindowId, new_surface: WindowId) {
        StandInHost::rebind_surface(self, logical, new_surface);
    }

    fn unbind_identity(&mut self, logical: LogicalWindowId) {
        StandInHost::unbind_identity(self, logical);
    }

    fn set_parking_suppressed(
        &mut self,
        owner: ParkingSuppressionOwner,
        windows: &BTreeSet<LogicalWindowId>,
    ) {
        StandInHost::set_parking_suppressed(self, owner, windows);
    }

    fn bind_presentation_suppression(
        &mut self,
        suppression: Rc<dyn StandInPresentationSuppression>,
    ) {
        StandInHost::bind_presentation_suppression(self, suppression);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        StandInPresenter::register_snapshot(self, stand_in, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        StandInPresenter::unregister_snapshot(self, stand_in);
    }

    fn drain_events(&mut self) {
        StandInHost::drain_events(self);
    }

    fn refresh_snapshots_if_due(&mut self, now: Instant) {
        StandInHost::refresh_snapshots_if_due(self, now);
    }

    fn snapshot_next_deadline(&self, now: Instant) -> Option<Instant> {
        StandInHost::snapshot_next_deadline(self, now)
    }

    fn sync_visibility(&mut self, visible: &BTreeSet<LogicalWindowId>, order_in: bool) {
        StandInHost::sync_visibility(self, visible, order_in);
    }

    fn reconcile_spaces(
        &mut self,
        spaces: &dyn StandInSpaceFacts,
        visible_spaces: &BTreeSet<SpaceId>,
        animated: &BTreeSet<LogicalWindowId>,
    ) -> SpaceReconcileOutcome {
        StandInHost::reconcile_spaces(self, spaces, visible_spaces, animated)
    }

    fn relocate_for_space_change(
        &mut self,
        window_id: LogicalWindowId,
        from_space: Option<SpaceId>,
        to_space: SpaceId,
        reason: &str,
        queue_rebuild_if_hidden: bool,
        retire_with_notice: bool,
    ) -> StandInSpaceRelocation {
        StandInHost::relocate_for_space_change(
            self,
            window_id,
            from_space,
            to_space,
            reason,
            queue_rebuild_if_hidden,
            retire_with_notice,
        )
    }

    fn retire_for_other_space(&mut self, window_id: LogicalWindowId, keep_space: SpaceId) {
        StandInHost::retire_for_other_space(self, window_id, keep_space);
    }

    fn with_background_space(
        &mut self,
        target_space: SpaceId,
        existing_proxies: &BTreeSet<LogicalWindowId>,
        gate: BackgroundPresentationGate,
        run: &mut dyn FnMut(&mut dyn StandInHostPort),
    ) {
        StandInHost::with_background_presenter(
            self,
            target_space,
            existing_proxies,
            gate,
            |session| {
                let mut port = PresenterBackedPort { presenter: session };
                run(&mut port);
            },
        );
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        StandInPresenter::set_controls_visible(self, stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        StandInPresenter::present_controls(self, stand_in, controls);
    }

    fn follow_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        StandInHost::follow_frame(self, stand_in, rect)
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        StandInPresenter::begin_stand_in_frame_timeline(self, stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        StandInPresenter::set_stand_in_frame(self, stand_in, rect)
    }

    fn begin_stand_in_flight(&mut self, stand_in: StandIn, target: Rect, duration_ms: u64) -> bool {
        StandInPresenter::begin_stand_in_flight(self, stand_in, target, duration_ms)
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        StandInPresenter::end_stand_in_frame_timeline(self, stand_in);
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        StandInPresenter::set_stand_in_opacity(self, stand_in, alpha);
    }
}

/// Bridges the semantic stand-in port to the domain layout seam, so engine
/// host layout passes drive whatever port the host was given.
pub(crate) struct StandInPresenterBridge<'a, S: StandInHostPort + ?Sized> {
    pub(crate) host: &'a mut S,
}

impl<'a, S: StandInHostPort + ?Sized> StandInPresenterBridge<'a, S> {
    pub(crate) fn new(host: &'a mut S) -> Self {
        Self { host }
    }
}

impl<S: StandInHostPort + ?Sized> StandInPresenter for StandInPresenterBridge<'_, S> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.host.present(stand_in, rect, content);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        self.host.move_to_space(stand_in, target_space)
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        self.host
            .present_on_space(stand_in, target_space, rect, mode, content)
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.host.set_mode(stand_in, mode);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.host.dismiss(stand_in);
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        self.host.order_in_standin(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.host.dismiss_with_fade(stand_in, duration_ms);
    }

    fn retire(&mut self, stand_in: StandIn) {
        self.host.retire(stand_in);
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        self.host.reveal_real(stand_in);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.host.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.host.present_controls(stand_in, controls);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.host.register_snapshot(stand_in, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.host.unregister_snapshot(stand_in);
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        self.host.stand_in_window_number(stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.host.stand_in_window_frame(stand_in)
    }

    fn retire_all(&mut self) {
        self.host.retire_all();
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        self.host.proxy_inventory()
    }

    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        self.host.settle(stand_in, landing);
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        self.host.begin_stand_in_frame_timeline(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        self.host.set_stand_in_frame(stand_in, rect)
    }

    fn begin_stand_in_flight(&mut self, stand_in: StandIn, target: Rect, duration_ms: u64) -> bool {
        self.host
            .begin_stand_in_flight(stand_in, target, duration_ms)
    }

    fn advance(&mut self, now: Instant) {
        self.host.advance(now);
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.host.end_stand_in_frame_timeline(stand_in);
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        self.host.set_stand_in_opacity(stand_in, alpha);
    }
}

/// Presents a semantic port over the domain presenter handed to a background
/// Space layout session. Only presenter methods are routed; the daemon-only
/// port operations fall back to the trait defaults during that scoped pass.
struct PresenterBackedPort<'a> {
    presenter: &'a mut dyn StandInPresenter,
}

impl StandInHostPort for PresenterBackedPort<'_> {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        self.presenter.present(stand_in, rect, content);
    }

    fn move_to_space(&mut self, stand_in: StandIn, target_space: SpaceId) -> bool {
        self.presenter.move_to_space(stand_in, target_space)
    }

    fn present_on_space(
        &mut self,
        stand_in: StandIn,
        target_space: SpaceId,
        rect: Rect,
        mode: StandInMode,
        content: StandInContent,
    ) -> bool {
        self.presenter
            .present_on_space(stand_in, target_space, rect, mode, content)
    }

    fn set_mode(&mut self, stand_in: StandIn, mode: StandInMode) {
        self.presenter.set_mode(stand_in, mode);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.presenter.dismiss(stand_in);
    }

    fn order_in_standin(&mut self, stand_in: StandIn) {
        self.presenter.order_in_standin(stand_in);
    }

    fn dismiss_with_fade(&mut self, stand_in: StandIn, duration_ms: u64) {
        self.presenter.dismiss_with_fade(stand_in, duration_ms);
    }

    fn retire(&mut self, stand_in: StandIn) {
        self.presenter.retire(stand_in);
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        self.presenter.reveal_real(stand_in);
    }

    fn retire_all(&mut self) {
        self.presenter.retire_all();
    }

    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        self.presenter.settle(stand_in, landing);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.presenter.set_controls_visible(stand_in, visible);
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presenter.present_controls(stand_in, controls);
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.presenter.register_snapshot(stand_in, target);
    }

    fn unregister_snapshot(&mut self, stand_in: StandIn) {
        self.presenter.unregister_snapshot(stand_in);
    }

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        self.presenter.stand_in_window_number(stand_in)
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        self.presenter.stand_in_window_frame(stand_in)
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        self.presenter.proxy_inventory()
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        self.presenter
            .begin_stand_in_frame_timeline(stand_in, target);
    }

    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        self.presenter.set_stand_in_frame(stand_in, rect)
    }

    fn begin_stand_in_flight(&mut self, stand_in: StandIn, target: Rect, duration_ms: u64) -> bool {
        self.presenter
            .begin_stand_in_flight(stand_in, target, duration_ms)
    }

    fn advance(&mut self, now: Instant) {
        self.presenter.advance(now);
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        self.presenter.end_stand_in_frame_timeline(stand_in);
    }

    fn set_stand_in_opacity(&mut self, stand_in: StandIn, alpha: f64) {
        self.presenter.set_stand_in_opacity(stand_in, alpha);
    }
}
