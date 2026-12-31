//! Forwarding implementations for the semantic stand-in host port.

use super::standin_host::StandInHostPort;
use super::*;
use slat_core::{LogicalWindowId, Point, SpaceId, WindowId};
use std::collections::BTreeSet;
use std::rc::Rc;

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
    fn set_controls_enabled(&mut self, enabled: bool) {
        (**self).set_controls_enabled(enabled)
    }
    fn controls_enabled(&self) -> bool {
        (**self).controls_enabled()
    }
    fn controls_pressed(&self) -> bool {
        (**self).controls_pressed()
    }
    fn control_capabilities(&self, window: LogicalWindowId) -> Option<StandInControlCapabilities> {
        (**self).control_capabilities(window)
    }
    fn update_control_hover(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        (**self).update_control_hover(point, focused)
    }
    fn clear_control_hover(&mut self, focused: Option<LogicalWindowId>) {
        (**self).clear_control_hover(focused)
    }
    fn begin_control_press(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        (**self).begin_control_press(point, focused)
    }
    fn update_control_drag(&mut self, point: Point, focused: Option<LogicalWindowId>) -> bool {
        (**self).update_control_drag(point, focused)
    }
    fn finish_control_press(
        &mut self,
        point: Point,
        focused: Option<LogicalWindowId>,
    ) -> Option<(LogicalWindowId, StandInControlAction)> {
        (**self).finish_control_press(point, focused)
    }
    fn take_control_actions(&mut self) -> Vec<(LogicalWindowId, StandInControlAction)> {
        (**self).take_control_actions()
    }
    fn refresh_controls_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        (**self).refresh_controls_capabilities(focused)
    }
    fn refresh_hovered_capabilities(&mut self, focused: Option<LogicalWindowId>) -> bool {
        (**self).refresh_hovered_capabilities(focused)
    }
    fn present_controls_cluster(
        &mut self,
        window: LogicalWindowId,
        focused: Option<LogicalWindowId>,
    ) {
        (**self).present_controls_cluster(window, focused)
    }
    fn refresh_controls_visibility(&mut self, focused: Option<LogicalWindowId>) {
        (**self).refresh_controls_visibility(focused)
    }
    fn hide_controls(&mut self) {
        (**self).hide_controls()
    }
    fn clear_controls(&mut self) {
        (**self).clear_controls()
    }
    fn reset_controls(&mut self) {
        (**self).reset_controls()
    }
    fn on_control_window_fact(
        &mut self,
        logical: LogicalWindowId,
        vanished: bool,
        focused: Option<LogicalWindowId>,
    ) {
        (**self).on_control_window_fact(logical, vanished, focused)
    }
}
