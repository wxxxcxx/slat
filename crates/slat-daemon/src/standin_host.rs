//! Compatibility seam for engine orchestration: the concrete stand-in host now
//! lives in the implementation package; this module exposes only the semantic
//! port, bridge, and test-only shim re-exports.

#[cfg(test)]
pub(crate) use slat_platform_api::SnapshotRuntime;
pub(crate) use slat_platform_api::{
    BackgroundPresentationGate, ParkingSuppressionOwner, StandInHostPort, StandInTeardown,
};
#[cfg(not(test))]
pub(crate) type StandInHost = std::rc::Rc<std::cell::RefCell<Box<dyn StandInHostPort>>>;
#[cfg(test)]
pub(crate) use slat_platform_macos::{StandInHost, StandInHostPorts};

use slat_core::{LogicalWindowId, Rect, SpaceId};
use slat_domain::{
    ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInControlsPresentation,
    StandInLanding, StandInMode, StandInPresenter,
};
use std::time::Instant;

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

#[cfg(test)]
mod tests;
