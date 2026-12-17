use super::helpers::{child_visibility, configure_effect_layer, resized_child_frames};
use super::presenter::SystemStandInPresenter;
use super::types::StandInWindow;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use spool_domain::{
    LogicalWindowId, ProxyInventory, Rect, SnapshotTarget, StandIn, StandInContent,
    StandInControlsPresentation, StandInLanding, StandInPresenter,
};

impl StandInPresenter for SystemStandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent) {
        let stand_in = legacy_logical_to_surface(stand_in);
        let presentation = self.presentation;
        let app_kit_rect = match self.app_kit_rect(rect) {
            Ok(rect) => rect,
            Err(_) => return,
        };
        // Timeline-aware present (ADR-0044 §2, 2026-12-04 Amendment
        // adjudication 4, Item #155): a present whose rect is an active
        // frame timeline's target is that episode's own endpoint
        // bookkeeping — the same layout episode decided the flight and
        // re-presented the cover. Re-framing here would teleport the stand-in
        // away from the frame the engine's next tick writes; content updates
        // alone must not touch the frame either way. Anything else (a rect no
        // timeline wants, a dismiss-side settle) is a genuine frame command
        // and ends the timeline's bookkeeping, the iron rule below.
        if self.frame_timeline_targets.targets(stand_in, rect) {
            // Endpoint bookkeeping or a content refresh arriving while the
            // timeline runs (for example a snapshot worker `Ready`): apply
            // the content, never the frame. The engine owns geometry for the
            // length of the timeline, and dropping the content would lose the
            // fresh capture (2026-12-04 Amendment adjudication 4; review
            // finding 1).
            self.ensure_standin(stand_in);
            if let Some(window) = self.windows.get_mut(&stand_in) {
                apply_content(window, content);
            }
            self.proxies.show(stand_in);
            return;
        }
        // An instant present wins over a timeline in progress: drop the
        // timeline's target bookkeeping first, so the frame write below is the
        // standing command and no later tick re-frames this stand-in toward a
        // stale target (ADR-0044 §2).
        self.frame_timeline_targets.end(stand_in);
        self.ensure_standin(stand_in);
        let Some(proxy) = self.proxies.get(stand_in) else {
            return;
        };
        proxy.window().setFrame_display(app_kit_rect, true);
        let Some(window) = self.windows.get_mut(&stand_in) else {
            return;
        };
        let bounds = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(app_kit_rect.size.width, app_kit_rect.size.height),
        );
        window.effect_view.setFrame(bounds);
        if let Some(layer) = window.effect_view.layer() {
            configure_effect_layer(&layer, presentation.corner_radius);
        }
        let (snapshot_frame, icon_frame) = resized_child_frames(bounds, presentation);
        window.snapshot_view.setFrame(snapshot_frame);
        window.icon_view.setFrame(icon_frame);
        window.band_view.setFrame(bounds);
        window.controls_view.setFrame(bounds);

        if let Some(controls) = window.controls.as_mut() {
            controls.set_standin_size(spool_domain::Size::new(
                bounds.size.width,
                bounds.size.height,
            ));
        }
        apply_content(window, content);
        // Showing a resident proxy: same order call as the old create-and-show
        // path, but the instance survives a later dismiss.
        self.proxies.show(stand_in);
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        // A timeline of a dismissed stand-in can never land: drop its
        // bookkeeping with the window.
        self.frame_timeline_targets.end(stand_in);
        self.hide(stand_in);
    }

    /// Destroy one proxy and its stand-in content. The daemon's wrong-Space
    /// rebuild re-presents afterwards so the new window binds to the target
    /// Space: a resident proxy keeps the Space it was first ordered in on,
    /// and ordering it in again does not rebind it (ADR-0024, which ADR-0038
    /// §5 keeps as the resident-proxy rule's only exception).
    fn retire(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.frame_timeline_targets.end(stand_in);
        self.windows.remove(&stand_in);
        self.proxies.retire(stand_in);
    }

    /// Settle a finished presentation from the landing decision.
    ///
    /// `Hide` orders the resident proxy out and keeps the window (and its
    /// decoded picture): the same instance is reused the next time this window
    /// is presented, so a later present without a capture still shows the last
    /// one (ADR-0038 §5, Item #170). `KeepShown` leaves the proxy on screen
    /// exactly as the last `present` left it. Neither branch recreates a
    /// window.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        match landing {
            StandInLanding::Hide => {
                self.dismiss(stand_in);
            }
            StandInLanding::KeepShown => {
                self.keep_shown(legacy_logical_to_surface(stand_in));
            }
        }
    }

    fn begin_stand_in_frame_timeline(&mut self, stand_in: StandIn, target: Rect) {
        let stand_in = legacy_logical_to_surface(stand_in);
        // The engine owns the stand-in's frame from here: record the rect its
        // timeline heads for, so a present at that rect applies content only
        // (2026-12-04 Amendment adjudication 4).
        self.frame_timeline_targets.begin(stand_in, target);
    }

    /// One interpolated frame, written directly to Spool's own `NSWindow`
    /// (ADR-0046 as amended by Item #155). No AppKit animation is started, no
    /// `animationDuration` is set and no `animator()` proxy is used: the
    /// engine's tick is the only thing moving this window, exactly like the
    /// real windows it shares the timeline with. The effect view resizes with
    /// the window and its children track it by autoresizing, so the frame
    /// write is the whole cost of a tick.
    fn set_stand_in_frame(&mut self, stand_in: StandIn, rect: Rect) -> bool {
        let stand_in = legacy_logical_to_surface(stand_in);
        let Some(window) = self
            .proxies
            .get(stand_in)
            .map(|proxy| proxy.retained_window())
        else {
            return false;
        };
        let Ok(app_kit_rect) = self.app_kit_rect(rect) else {
            return false;
        };
        window.setFrame_display(app_kit_rect, true);
        true
    }

    fn end_stand_in_frame_timeline(&mut self, stand_in: StandIn) {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.frame_timeline_targets.end(stand_in);
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        let stand_in = legacy_logical_to_surface(stand_in);
        if let Some(controls) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            controls.set_visible(visible);
        }
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        let stand_in = legacy_logical_to_surface(stand_in);
        if let Some(layers) = self
            .windows
            .get_mut(&stand_in)
            .and_then(|window| window.controls.as_mut())
        {
            layers.present(&controls);
        }
    }

    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}

    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<LogicalWindowId> {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.window_attributes(stand_in)
            .map(|facts| legacy_surface_to_logical(facts.window_id))
    }

    fn stand_in_window_frame(&self, stand_in: StandIn) -> Option<Rect> {
        let stand_in = legacy_logical_to_surface(stand_in);
        self.window_frame(stand_in)
    }

    /// Order every proxy out and drop it. Daemon shutdown retires windows;
    /// pause and Stage Manager only dismiss (hide) them.
    fn retire_all(&mut self) {
        SystemStandInPresenter::retire_all(self);
    }

    fn proxy_inventory(&self) -> ProxyInventory {
        SystemStandInPresenter::proxy_inventory(self)
    }
}

/// Apply one content payload to an existing stand-in's views without
/// touching any frame. Shared by the full `present` (after its frame and
/// child geometry) and the flight-aware branch (whose frame AppKit owns for
/// the length of the animation).
///
/// The picture arrives **already blurred** (Item #162): the pass that softens
/// the capture runs once on the snapshot worker's thread, when the decoded
/// `CGImage` is still in hand, so this function never blurs on the engine
/// loop. What is left here is a decode, and the decoded picture is cached by
/// the capture that produced it — a layout episode re-applies one capture many
/// times, and only the first of those decodes.
fn apply_content(window: &mut StandInWindow, content: StandInContent) {
    let visibility = child_visibility(&content);
    window.snapshot_view.setHidden(visibility.snapshot_hidden);
    window.icon_view.setHidden(visibility.icon_hidden);
    match content {
        StandInContent::Snapshot(Some(screenshot)) => {
            let radius = screenshot.blur_radius as usize;
            let Some((decoded_now, picture)) = window.snapshot_picture.picture(&screenshot) else {
                // The capture could not be decoded: keep whatever the view
                // shows now rather than blanking the picture.
                return;
            };
            window.snapshot_blur_radius = radius;
            if decoded_now {
                window.snapshot_view.setImage(Some(&picture.view_image));
                if let Some(controls) = window.controls.as_mut() {
                    // The band crops the same source the picture shows.
                    controls.set_snapshot_image(Some(picture.image.clone()));
                }
            }
        }
        StandInContent::Snapshot(None) => {
            // Keep the last frame while the worker refreshes the proxy. The
            // image is stretched to the new bounds by AppKit. With no frame
            // yet this leaves the backdrop and badge visible.
        }
    }
}
