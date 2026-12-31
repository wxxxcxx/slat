//! `StandInHostPort` implementation for the daemon stand-in host, plus the
//! two thin directional bridges between the semantic port and the domain's
//! `StandInPresenter` layout seam.

use super::host::StandInHost;
use super::port_bridge::PresenterBackedPort;
use slat_core::{LogicalWindowId, Point, Rect, SpaceId, WindowId};
use slat_platform_api::legacy::{StandIn, StandInContent, StandInMode, StandInPresenter};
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

    fn set_controls_enabled(&mut self, enabled: bool) {
        self.controls.spec.enabled = enabled;
    }
    fn controls_enabled(&self) -> bool {
        StandInHost::controls_enabled(self)
    }
    fn controls_pressed(&self) -> bool {
        StandInHost::controls_pressed(self)
    }
    fn control_capabilities(
        &self,
        window: LogicalWindowId,
    ) -> Option<slat_platform_api::StandInControlCapabilities> {
        StandInHost::control_capabilities(self, window)
    }
    fn update_control_hover(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        StandInHost::update_control_hover(self, point, focused)
    }
    fn clear_control_hover(&mut self, focused: Option<LogicalWindowId>) {
        StandInHost::clear_control_hover(self, focused);
    }
    fn begin_control_press(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        StandInHost::begin_control_press(self, point, focused)
    }
    fn update_control_drag(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        StandInHost::update_control_drag(self, point, focused)
    }
    fn finish_control_press(
        &mut self,
        point: Point,
        focused: Option<LogicalWindowId>,
    ) -> Option<(LogicalWindowId, slat_platform_api::StandInControlAction)> {
        StandInHost::finish_control_press(self, point, focused)
    }
    fn take_control_actions(
        &mut self,
    ) -> Vec<(LogicalWindowId, slat_platform_api::StandInControlAction)> {
        StandInHost::take_control_actions(self)
    }
    fn refresh_controls_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        StandInHost::refresh_controls_capabilities(self, focused)
    }
    fn refresh_hovered_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        StandInHost::refresh_hovered_capabilities(self, focused)
    }
    fn present_controls_cluster(
        &mut self,
        window: LogicalWindowId,
        focused: Option<LogicalWindowId>,
    ) {
        StandInHost::present_controls_cluster(self, window, focused);
    }
    fn refresh_controls_visibility(&mut self, focused: Option<LogicalWindowId>) {
        StandInHost::refresh_controls_visibility(self, focused);
    }
    fn hide_controls(&mut self) {
        StandInHost::hide_controls(self);
    }
    fn clear_controls(&mut self) {
        StandInHost::clear_controls(self);
    }
    fn reset_controls(&mut self) {
        StandInHost::reset_controls(self);
    }
    fn on_control_window_fact(
        &mut self,
        logical: LogicalWindowId,
        vanished: bool,
        focused: Option<LogicalWindowId>,
    ) {
        StandInHost::on_control_window_fact(self, logical, vanished, focused);
    }
}
